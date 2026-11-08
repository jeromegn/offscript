# Oxc frontend: remove the dynamic Boa fallback

Branch `agent/oxc-frontend`. Started by merging trunk `6a73e37f`; refreshed
through `751d8218`, `56e02f2f`, and `ee320280`. No stash, push, protected-file
edit, checkpoint gate, or external scratch. Receipts: `target/oxc-boa-audit/`.

## Deliverable and remaining count

**Remaining supported cases needing Boa: 0.** Removed the eval Boa parse,
`Unit::PreparedScript`, compatibility scope materialization, `RetryBoa`, and
the backend's `translate_script_showing` wrapper. JAWSM's public Boa lowering
remains for WP3/WP4. WP2 independently removed the test-only Boa parse in
`src/syntax_support/oxc.rs`; its equivalent boundary test survives the merge.

Every eval retains its checked Oxc owner. Complete independent callable trees
can remain interpreted when a sibling needs native lowering. Trees containing
unsupported bodies, private/initializer contexts, or unsafe native ancestors
stay native. Admission reuses the original full-tree recipe checks, rolls back
an entire rejected tree, and preserves the class/new.target and derived-this
guards. Eval in `with` skips interpreter planning up front.

Plans use catalog function IDs instead of redundant byte starts: partial
selection has direct indexed lookup and does not need another map or larger
plan header. The blocked-descendant flags are one compile-local byte per
catalog function, bounded by input and released after preparation. There is
no new runtime cache, root, host/Wasm crossing or per-call allocation.
Tiered cache identity: `tier0-oxc-eval-native-trees-v118`.

Minimal ownership extensions: `src/oxc_native.rs` admits native Oxc owners;
`src/lazy/oxc.rs` indexes selected bodies by their catalog IDs. Changes in
`src/tier0.rs` are confined to eval plan admission and its shared collector.

## Delete-first dependency inventory

Scratch commit `10e36ae0` stops direct/indirect compatibility parses with
`BOA_AUDIT_DIRECT_EVAL` / `BOA_AUDIT_INDIRECT_EVAL`; `1f875a5f` reverts it.
The immutable audit binary and baseline are saved with the receipts.

Full linked threshold-2 and independent infinity audit corpora each ran 1,106
cases and lost the same 18 files. Exact names under `tests/js/`, `.js` omitted:

```text
oxc-catalog-layouts
oxc-eager-dynamic-boundary
oxc-early-errors
oxc-lazy-closures
oxc-native-direct-eval
oxc-native-eager-child
oxc-tiered-callable-eval
oxc-tiered-eval-callable-shapes
oxc-tiered-eval-factories
tier0-catch-direct-eval-declarations
tier0-deferred-preparation
tier0-direct-eval-retention
tier0-direct-eval
tier0-eval-contexts
tier0-eval-sloppy-labels
tier0-eval-super-update
tier0-initializer-contexts
tier0-merged-recipes
```

All 18 now pass. Whole-module audit: 1,106 variants pass. Clean eager Test262
sweeps: 20,042/20,078 at both optimization settings; all 36 non-passing
variants reproduce directly on the frozen baseline.

Explicit threshold-2 Test262 audits: unoptimized 20,046/20,078 (no markers),
shipping 20,008/20,078. Disabling Boa loses 38 passing variants across these
30 files, expressed exactly with shell brace expansion:

```text
annexB/language/eval-code/direct/var-env-lower-lex-catch-non-strict.js
language/{expressions,statements}/class/elements/arrow-body-{,private-}derived-cls-direct-eval-contains-superproperty-{1,2}.js
language/expressions/class/private-{getter,method,setter}-brand-check-multiple-evaluations-of-class-{eval,eval-indirect,realm}.js
language/expressions/class/private-static-{field,getter,setter}-multiple-evaluations-of-class-{direct-eval,eval-indirect,realm}.js
language/expressions/class/private-static-method-brand-check-multiple-evaluations-of-class-{direct-eval,eval-indirect,realm}.js
```

All 38 now pass. Every marker-bearing batch was isolated: 462 variants across
260 files, baseline and final both 438/462 at both optimization settings;
zero pass losses. The 24 inherited failures access caller-private names.
Use explicit `FERROSCRIPT_TIER_THRESHOLD=2`, `FERROSCRIPT_UNITS_DEBUG=1` and
in-process batches of 2 or 32. Batch size 1 loses lazy metadata between its
compile/execute processes. Discard the earlier resumed reports, whose tier
environment was absent from the reuse identity. Clean audit logs are
`audit-debug*.log`, `audit-tiered*.log`; exact losses are in
`audit-isolated-summary.json`. Final runs: `tree-complete-test262*.log`.

## Correctness and lane-check selection

The new guarded JS regression covers callable eval, generators, regexp and
templates, class fields, private brand separation across repeated evaluations,
parameter/initializer eval, super-property field arrows, `with`, source
reflection, and mixed native/interpreted trees. It checks shared mutation,
nested closure creation, promotion, methods/getters, receiver/arguments and
lexical new.target with a generator sibling.

Final filtered linked corpus: 38 cases, 385 interpreter entries, 105 native
compilations, no failures, encoding checked at threshold 2. Independent corpus:
38 cases at infinity, no regressions or unexpected first-use native work.
Both whole-module JS variants pass. Earlier candidate library suite: 460 pass,
22 ignored; WP2's replacement boundary test also passes. The final
SourceIndex-only trunk refresh builds and passes the encoded tiered regression.

Lane-check directories: `language/eval-code`, `language/expressions/class`,
`language/statements/class`, `built-ins/eval`, `built-ins/Function`, `annexB`,
`language/function-code`, `language/arguments-object`.

## Cost and measurements

An initial native-only deletion had an unacceptable large-mixed-eval result:
0.214G -> 3.884G instructions and 44 -> 78 MB RSS. Keeping complete eligible
callable trees interpreted removes that eager sibling compilation. This is
why the final implementation includes partial tree admission.

Matched release measurements against frozen supplied main `6a73e37f`, CPU 14
under its lock, absolute seeded cache paths. Five paired samples for normal
preparation/factories; three for the large cases, plus seven repeated pairs
for the flat large case. Final measured binaries precede the last
SourceIndex-only merge; SHA-256 and raw data are in `tree-metrics/`.

| Work | Main M instructions | Final | Change |
| --- | ---: | ---: | ---: |
| Bowser base preparation | 860.860 | 860.847 | -0.002% |
| Bowser TypeScript preparation | 1,268.744 | 1,268.154 | -0.047% |
| 30 cold eval/class factories | 1,520.922 | 1,488.312 | -2.14% |
| 119 KB eval, 20 uncalled functions + generator, seven pairs | 213.951 | 197.568 | -7.66% |
| Same shape with nested closures | 219.621 | 199.220 | -9.29% |

CLI combined `.text*`: 47,648,768 -> 45,843,616 bytes (-3.79%). Before trunk
refreshes, the isolated deletion measured -2.14% on factories and -3.84% text;
those receipts remain in `final-metrics/`.

**No general RSS win.** Factory RSS 46,072 -> 44,908 KiB is within host noise.
The large case repeats at 43,948 -> 47,760 KiB (+3.7 MiB), despite minor faults
4,722 -> 4,573. Nested case: 44,296 -> 48,240 KiB. Normal cached preparation
RSS deltas are under 1.3 MiB. Page vs QuickJS-NG: 0.162/0.177 s,
65.1/35.1 MiB, 11,415/8,680 faults; timings are host observations.

## Next

Profile the large-eval RSS increase. The checked AST/arena remains live across
lowering; shortening that lifetime or compacting the native shell is a specific
follow-up, not a proven attribution. Native-only trees, retained reflected
source, the shared interner and the small-process floor remain costs.
Caller-private eval, super-call eval and derived-this TDZ gaps are inherited.
WP2/WP3 can now delete the unused compatibility catalog/outliner and Boa lowerer.
`git diff --check` and `scripts/agents.py check --path .` pass before handoff.
