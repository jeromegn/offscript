# Tail language: eval-code and Annex B fixes

Lane tail-language, on `test262/trunk` 3a18c6b. Scope: `/data/ferro-agents/lanes/tail-language.files`
(126 files, 156 variants). Clusters come from `scripts/test262-clusters.py` on an unoptimized run.

## Fixed

- Annex B.3.3 block functions in sloppy direct eval: the eval unit's Annex B copies go to its
  variable environment, the scope the hoisted var declarations were made in (set at the
  declaration marker, not the caller's lexical scope). Code: `vendor/jawsm/src/lib.rs`
  (eval prologue).
- Hoisted `var` declarations without an initializer no longer erase the value of an existing
  binding in any scope, including a parameter re-declared by eval. Code:
  `vendor/jawsm/src/wasm.rs`, `fs_declare_binding`.
- Sloppy direct eval in parameter expressions (functions and arrows): a var or function name
  bound in the parameter scope is a SyntaxError. Flag bit 512 (in parameter expressions) and
  `fs_eval_check_parameter` in `src/dynamic.rs`. A function body is no longer treated as a
  parameter expression when it is a default value of another function.
- `arguments` in a private instance field initializer is a SyntaxError for direct eval, as for
  public fields (`in_field_initializer` was not set for private fields).
- A top-level `using` or `await using` in direct eval code is an early SyntaxError
  (`src/units.rs`).

## Not fixed (remaining causes, with variant counts from the 156-variant run)

- Direct eval referencing enclosing private names (`this.#m` in eval): the eval unit cannot
  see the caller's private environment layout, so it reports "needs more of its caller's
  context" (24 variants). Needs the caller's private layout passed into the eval request.
- Top-level `await using` in module bodies: the Script-root resource check rejects it on the
  dynamic module path (7 variants); `await using` inside async generator bodies is also
  unsupported lowering (4 variants).
- `super()` inside an arrow in a derived constructor is explicitly unsupported
  (docs/test262-derived-arrow-context.md) (4 variants).
- Direct eval new.target and super inside arrows, and eval completion values in `try` (6 variants).
- Eval source with lone surrogates is refused before compilation: the host reads UTF-8 (S7.4 comments, 4 variants).
- Function name for a parenthesized assignment target `(fn) = function(){}` needs the parser to keep
  the parentheses (2 variants).
- Tagged-template cache across eval inner functions (2 variants); `tco-non-eval-*` traps (4 variants).

## Measurements

- Tail list, unoptimized, before (trunk 3a18c6b) and after this lane's fixes: 0 of 156 variants
  pass before; 97 after (run before the top-level `using` early error, which is not included
  in that count). No variant that passed before fails after.
- Stratified sample, shipping configuration: 557 of 559 pass, 0 variants regressed against
  `trunk-status.json`.
- Performance gate against `ferroscript-3a18c6b`: every metric within ±0.3% instructions;
  compile instructions unchanged; wasm size 7 bytes smaller.

## Tests

Direct eval cannot appear in `tests/js` (the static compile path reports "unsupported JavaScript
lowering: eval"), so these fixes are covered by the Test262 tail list only. The lib test target
was not confirmed to complete on this host (killed by the memory limit, then timed out with two
threads).
