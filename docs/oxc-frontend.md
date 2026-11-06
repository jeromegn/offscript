# Oxc native class fields and instance brands

Branch `agent/oxc-frontend`, based on `de21a758` (fast-forward merged).
This deliverable removes the uncomputed-field/instance-branding native guard.
Preparation, tier-0 emission, runtime helpers, unit formats and cache identities
are unchanged. Boa remains reachable; this is not its deletion checkpoint.

## Implementation

- Oxc class plans describe instance/static private fields, methods and accessor
  pairs. Descriptor indices and instance/static storage indices remain separate;
  getter/setter pairs share one descriptor. Private method keys have one owned
  UTF-16 representation rather than duplicate method/descriptor buffers.
- One raw initializer helper per class handles instance fields and brands
  instance private methods/accessors before the first field initializer.
  Base constructors call it after the construct-only check and before parameter
  defaults. Derived constructors call it after successful BindThisValue.
- Default constructors needing initialization have native bodies, including
  superclass forwarding and superclass-returned replacement objects.
- Lexical constructor arrows call the same initializer through the constructor
  retained in their super cell. This also supplies the correct class-side Scope
  for parameter/block arrows and arrows called after construction returns.
  The compiler carries the helper name only along lexical constructor edges;
  ordinary child functions and independent class constructors do not inherit it.
- Static fields and blocks run after all methods and the inner class binding are
  installed. Each static block has its own function/var scope. Protected cleanup
  restores the home object and class scope; a throwing static initializer clears
  its temporary constructor root. Instance-only base class setup adds no try.
- NamedEvaluation precedes static initialization and preserves UTF-16 keys,
  including lone surrogates. Field `this`, `super`, and `new.target` retain their
  initializer contexts; ordinary nested functions establish independent ones.
- The existing tier-up base-constructor hook now also follows the constructor
  call check, so calling a class without `new` cannot run field side effects.

## Cost and memory

All AST references and class plans die with the native compile. No AST cache,
retained request state, global pool or runtime format is added. The compiler has
one optional helper-name field, restored after each constructor compile.

Instance initialization adds one direct Wasm helper call, using the class-side
Scope and shared empty arguments; it allocates no Function or argument wrapper.
Field values/closures and private brand storage still allocate as semantics
require. Static initialization adds one direct call per class evaluation and
one per static block; captured block declarations retain their own Scope.
Uncomputed keys need no per-instance conversion or computed-key storage.

Expected benefit: these promotions avoid Boa parse/scope/lowering allocations.
No preparation-RSS, page-fault, binary-text or print(0)-RSS reduction is claimed:
Boa still serves eager compilation and remaining native fallbacks. Per the lane
instructions, checkpoint measurements and the four-workload Zoo check are left
to the integrator. Ordinary function lowering emits no new instructions when
there is no class initializer context.

## Validation

All runs use threshold 2 where applicable and agent build/test wrappers.
Receipts are under `target/oxc-fields/` (not committed).

- Final encode-checked filtered linked corpus: 16 variants, 58 promotions,
  **56 oxc / 2 Boa**, zero failures (`selection-final.log`). Selection:
  `oxc-native-instance-fields,oxc-native-static-fields,class-field-,`
  `class-static-block-var-scope,tier0-class-field-captures`.
  Both Boa requests are the existing `for-in` rejection in the capture fixture,
  once per compiler configuration. No global remaining-fallback count was run.
- New regression independent corpus, encode checked and
  `FERROSCRIPT_OXC_NATIVE_STATS=assert`: four variants, **46 oxc / 0 Boa**, zero
  regressions (`independent-final.log`). Ten heat promotions in each run;
  zero first-use native contexts or first-call native bodies.
- Ordinary whole-module regressions: four variants, all pass, default and
  unoptimized (`ordinary-final3.log`). Coverage includes field/parameter order,
  branding/accessor pairs, replacement receivers, closure captures, names,
  reflection/order, static block scopes, and exceptional home/scope restoration.
- Extra scratch native checks cover constructor-arrow initialization (including
  escaped/nested arrows) and lone-surrogate inferred names: CLI linked lazy
  execution with encode checking and assert stats, **15 oxc / 0 Boa**, exit 0
  (`native-extra.js`, `native-extra.log`). These checks cannot be ordinary JS
  regressions yet: the eager syntax gate rejects field-bearing super arrows,
  and eager field-name lowering mishandles lone-surrogate inferred names.
- Test262 `language/statements/class/elements/private-methods` and
  `language/statements/class/elements/evaluation-error`: **22/22**, repeated
  with `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`: **22/22**. Logs:
  `test262.log`, `test262-optimized.log`.
- `git diff --check` and `scripts/agents.py check --path .` pass.

## Next step and risks

Run the standard lane check before integration, particularly Zoo and the complete
native request counter. Computed keys and complex heritage remain guarded;
continue there next, followed by eager eval children and streaming wide calls.
The focused existing selection also demonstrates a remaining `for-in` request.
Broader assert-on-all-tests and stage-4 Boa removal have not been achieved.
Preserve the general fallback while removing the next guards. Eager arrow-field
support and surrogate-name repair are separate remaining compatibility work.
