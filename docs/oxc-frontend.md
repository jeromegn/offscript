# oxc early-error frontend

Branch: `agent/oxc-frontend`, based on `ede4e098`.

## Implemented

Production script, module, dynamic eval, Function-constructor, REPL evaluation,
and native module-graph entry points validate with oxc before Boa lowering.
Regex literal validation and semantic syntax checking are enabled. Catalogs
retain only an error string on failure; valid catalogs reuse their existing
parse/scopes instead of adding another validation pass. Native-only scripts
now pay one oxc parse/semantic pass before their still-required Boa lowering.

Classic scripts use the Script goal, including inherited strictness; they no
longer borrow CommonJS's return/new.target permission or module lexical rules.
Direct eval inherits new.target, super-property/call, arguments restrictions,
and the actual enclosing private-name spellings. Indirect eval starts with the
ordinary sloppy Script context. Constructor parameters and bodies are checked
separately, then together, including generator/async forms. Constructor shape
checking and eval's literal fast path use oxc instead of Boa. When tiered, the
catalog supplies the combined constructor check without an extra parse.

Dynamic Boa parse failures after successful validation are lowering limitations
(`Unsupported` / guest TypeError), never a second source of SyntaxError.
Caller-environment declaration conflicts remain runtime instantiation checks.
Diagnostics use one-based lines and UTF-16 columns, including CR, CRLF, and
Unicode line separators. Guest dynamic error types/messages are unchanged.

Private-name metadata uses the existing direct-eval parameter-text channel.
Names are newline separated (identifier spellings cannot contain newlines),
stored once in static unit data, and materialized only for an intrinsic eval.
Class functions containing direct eval conservatively remain native until
bytecode carries the private-name environment. The tiered cache identity is v49.
Executing eval that actually uses external private names or a super call still
has its existing native-lowering limitation; valid syntax reaches TypeError.

## Vendored compatibility

See `vendor/oxc_parser/BOWSER-PATCH.md`, `vendor/oxc_ast/BOWSER-PATCH.md`,
`vendor/oxc_ast_macros/BOWSER-PATCH.md`, and
`vendor/unicode-id-start/BOWSER-PATCH.md` for upgrade instructions.

- Parser exposes the inherited new.target grammar context independently of return.
- SemanticBuilder borrows the enclosing context; ordinary functions reset the
  super/arguments context, arrows inherit it, and private names remain lexical.
- A real CallExpression target variant preserves Annex B call-target subtrees.
  Strict, destructuring, optional-call, and logical-assignment targets are still
  rejected. All four AST walkers and generated inheritance/derive helpers agree.
  Existing unsupported-target emission leaves runtime ReferenceError behavior
  to native lowering. AST target payload sizes do not increase.
- Backported Unicode 17 identifier tables fix 32 otherwise passing variants.
  TSRS's exact dependency pin prevents a simple lockfile version update. The
  lookup implementation is unchanged; aligned static table layouts grow by
  328 bytes (10,080 to 10,408), not a runtime allocation.

## Validation

Independent oxc source audit of the requested Test262 families: **47,217 source
variants, zero mismatches**, including **8,172 parse-negative variants** from
4,398 files. It also checks positive source, so rejecting valid syntax cannot
look like success. The ignored `early_errors::tests::test262_source_audit` reads
a JSON source inventory from `FERROSCRIPT_OXC_CASES`; the local inventory and
full failure lists are scratch under `target/`. Six focused unit tests cover
contexts, constructor goals, Annex B restrictions, and UTF-16 coordinates.

Test262 execution selection: `language/global-code`, `language/eval-code`, plus
23 exact Unicode/Annex B compatibility fixtures. Both unoptimized and optimized
runs: **564/568 pass**, identical variant statuses to main `2d70d61e`'s cached
binary. Existing failures, sloppy and strict: direct/new.target-arrow.js and
direct/super-call-arrow.js. No new failure was observed.

Two new tests/js regressions pass as ordinary modules. At threshold 2 the
filtered new-case corpus passes four cases (both optimization variants).
The existing tier0-eval-expressions corpus also passes both variants at 2.
The isolated source audit did not reproduce further Annex B syntax failures;
it does not establish correctness of Annex B runtime hoisting (#28765/#28146).

No Zoo, preparation-time, instruction, or RSS benchmark was run in this lane.
Expected cost: regex checking adds work; native-only compilation adds oxc
validation while retaining Boa lowering. Tiered catalogs share validation and
emission. Eval literal decoding removes its Boa parse/interner; metadata has
request/unit lifetime, with no new cache or unbounded retained roots.

## Protected boundary and integration next step

**The protected `src/conformance.rs` adapter still invokes Boa as its own syntax
preflight.** This lane did not edit the adapter, runner, gates, or agent scripts.
Consequently the repository-wide claim that Boa is never used for validation is
not yet true. The independent audit above avoids that preflight entirely and
proves the oxc results separately. The integrator must authorize replacing the
adapter preflight with this validator to finish that part of stage 1.

Run lane-check with the requested language directories: statements,
expressions, function-code, global-code, eval-code, directive-prologue,
literals, identifiers, white-space, comments, module-code; plus annexB/language
and built-ins/RegExp. Gate threshold-off against 2, check the full corpus and
js regressions, and measure Zoo/output/preparation before merging. No push.
