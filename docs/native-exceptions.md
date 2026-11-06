# Tier 0 arguments shadowing

Branch: `agent/native-exceptions`; base `cdc7c22e`.

## Change

BigInt literals now interpret, exposing an existing arguments-binding bug in
`oxc-native-eager-child.js`. A body `let arguments` disabled the implicit
arguments object needed by a default parameter. Preserve that object until
parameter/body environment separation has finished; suppress it only when the
lexical binding remains in the function environment. Explicit parameters named
`arguments` keep their existing behavior.

Compute arguments cleanup from the final environment layout. An uncaptured
implicit object appended after explicit bindings is released on return even
when a body lexical has moved into a child environment. Explicit bindings do
not trigger cleanup of a nonexistent appended slot.

Updated the old native-child comment and added `tier0-arguments-shadow.js`.
It exercises ordinary source and indirect-eval functions, lexical and parameter
shadowing, defaults reading arguments before body lexical initialization,
rest parameters, and arrows capturing arguments, this and new.target. Five
calls cover interpretation and promotion at threshold 2. Eval is feature guarded
for the whole-module harness.

Lazy cache identity: `tier0-arguments-shadow-v83`.

## Cost and lifetime review

No runtime helper, opcode, host crossing, cache, or persistent representation
is added. The existing arguments object and child environment are created when
needed for distinct parameter/body bindings. Only bodies requesting implicit
arguments scan their final explicit keys once at emission. Cleanup uses the
existing release mechanism and preserves captured arguments. Performance/RSS
measurements are left to the integrator; no speed or resident-memory gain is
claimed.

## Validation

Logs live under `target/arguments-*.log` (uncommitted).

- Full independent corpus at infinity: 890 cases, zero regressions and zero
  below-threshold native work, both optimization settings.
- Full independent corpus at threshold 2: 890 cases, zero regressions across
  both optimization settings.
- Full linked corpus at threshold 2: 890 cases, zero failures; 12,388
  interpreter entries and 4,767 native compilation attempts.
- Library suite: 368 passed, zero failed, 20 ignored.
- Whole-module regression: both optimization settings pass.
- Test262 at threshold 2, unoptimized and optimized: 2,330/2,340 pass in each.
  Compared with pre-change CLI runs (2,329/2,340), both have zero regressions
  and fix `language/statements/function/arguments-with-arguments-lex.js`.
  The remaining failures are eight eval arrow/arguments SyntaxErrors and
  `arrow-function/{eval-var-scope-syntax-err,scope-body-lex-distinct}.js`.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Test262 directories for lane-check/merge queue, at threshold 2:

- `language/arguments-object`
- `language/eval-code`
- `language/expressions/arrow-function`
- `language/statements/function`

## Risks and next step

The change uses existing scope splitting and runtime cleanup rather than a new
binding representation. The integrator should run lane-check and merge gates.
No checkpoint/performance gates were run in this session.
