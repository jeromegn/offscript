# Oxc native computed classes, eager leaf children, wide calls and for-in

Branch `agent/oxc-frontend`, based on `b02bd5e0` (session 18).
Tier-0 preparation recipes and emission, runtime helpers, unit formats and
cache identities are unchanged. Boa remains reachable; this is not its deletion checkpoint.

## Changes

- `f008f56d`: native class heritage accepts every supported oxc expression,
  retaining class-name TDZ and the existing constructor/prototype checks.
- `5920aa11`: computed method keys use the string/Symbol helpers; computed field
  keys convert once, in class-element order, and live under raw private offsets
  in a per-class Scope. Static initialization follows all key evaluations.
  Anonymous computed-field initializers receive names before their observable
  static initialization. The selected-child class seam retains its old guards.
- `0c41b47f`: eager ordinary leaf functions use oxc, including children of eval
  units. Named expressions retain their immutable self environment; declarations
  use the outer binding. Reuse the owner's oxc parse when available; parse extra
  syntax only when an eager ordinary child exists. Children have explicit native
  counters rather than hiding eager compilation behind their creator helper.
- `054e260f`: calls, `new` and non-spread `super` calls above 64 arguments stream
  into one JSArgs and reuse one value local. Remove the width guard. Preserve
  receiver/argument order, constructor validation order, suspension and guarded
  self-tail calls. Clear the buffer root before dispatch.
- `52ba6bda`: native for-in uses the existing ordinary snapshot and lazy Proxy
  helpers, including deletion-epoch checks. Retain head TDZ, per-iteration
  captured environments, destructuring declarations, labels and cleanup.
  Both native emitters now box primitive targets, matching the interpreter;
  the eager compiler previously omitted string indices. The legacy borrowed
  statement seam remains on its existing fallback.
- `4f4cbfeb`: eager leaf arrows use oxc too, preserving eval-created lexical
  this/arguments/new.target and super-property deletion. Classify parameter and
  body lexical bindings named arguments before creating an implicit object.
  Compute method keys without interning an unused placeholder string.

## Cost and memory

Class plans and parsed ASTs die after compilation. No cache, queue, pool,
request lifetime, native format or runtime representation changes.
Computed method keys need only one reusable local. Field keys need one slot per
computed field in the live class Scope; per-instance initialization neither
re-evaluates keys nor repeats ToPropertyKey. Anonymous classes with computed
fields need their own captured Scope. Static computed keys remain in that Scope.
Uncomputed classes do not allocate the computed-element prefix vectors.

Eager children avoid Boa body lowering, but transitional outlining still has
Boa syntax/scopes and can parse oxc owner syntax again. Non-leaf children and
super-calling eager arrows keep the general fallback.
Wide argument evaluation has a constant compiler/frame-local live set, one
argument array and no intermediate array copy. Expression lowering itself still
uses locals as needed. Earlier arguments stay rooted across yield/await.
For-in adds no runtime enumeration representation. Plain heads retain the
snapshot fast path; captured lexical heads allocate the required environments
and use protected cleanup. Non-capturing heads avoid a new try region. Primitive
boxing adds a once-per-loop ToObject call; object targets retain their identity.

Expected benefit is fewer Boa lowerings and bounded wide-call compiler live
sets. Zoo, instructions, binary text size and print(0) peak RSS are left to the
integrator as instructed. No resident-memory or speed improvement is claimed
without those measurements. Boa is still reachable, so its removal checkpoint
and the requested text/RSS receipt have not been reached.

## Validation

Receipts are under `target/oxc-keys/` (not committed). Threshold 2 where relevant;
all compilation and Test262 commands use the agent wrappers.

- Final combined encode-checked assert selection: **12 linked variants,
  52 oxc / 0 Boa promotions and 6 oxc / 0 Boa eager children**. Independent:
  **12 variants, no regressions**, 63 oxc promotions and 6 oxc eager children
  (`final2-selection.log`, `final2-independent.log`). Computed-key-closure and
  eager-child ordinary recheck: 4/4 (`final2-ordinary.log`).
- Suspending heritage and computed keys: two linked variants, **8 oxc / 0 Boa**,
  no failures (`suspending-class.log`); two independent variants without
  regressions and two ordinary variants pass (`suspending-independent.log`,
  `suspending-ordinary.log`).
- Classes, earlier encode-checked linked corpus: four variants, 16 promotions,
  **16 oxc / 0 Boa**, no failures (`selection-final.log`).
- Classes, encode-checked independent corpus with assert stats: four variants,
  no regressions (`independent.log`). Ordinary class selection: 14/14 variants,
  default and unoptimized (`ordinary.log`).
- Native-only computed initializer naming check passes after warmup: function,
  arrow, Symbol-keyed class and lone-surrogate-keyed class, including observed
  names in static initialization (`naming-final.log`). The interpreter/eager
  compiler still omit computed initializer names; keep this check separate.
- Eager children, final encode-checked linked selection: six variants,
  42 promotions, no failures or Boa fallback (`children-final.log`).
- Wide calls, encode-checked linked selection: two variants, 18 promotions,
  **18 oxc / 0 Boa**, no failures (`wide-final.log`). Ordinary eager-child/wide
  selection: 4/4 variants (`wide-ordinary.log`).
- For-in, encode-checked linked selection: four variants, 16 promotions,
  **16 oxc / 0 Boa**, no failures (`forin-final.log`).
- Test262 accessor-name-inst/static: **84/84**, repeated optimized **84/84**.
  Call/new directories: **285/289** at both settings. The four eval-tail-call
  failures reproduce on starting revision `b02bd5e0` (4/4 failures), verified
  with the same wrapper (`baseline-test262.log`).
- Test262 for-in: **206/206** at both settings (`forin-test262-final.log`,
  `forin-test262-optimized.log`). Arrow lexical this/arguments/new.target and
  returned-new.target closure: **8/8** at both settings (`arrow-test262*.log`).
- Ordinary for-in/deletion selection: **4/4** (`forin-ordinary.log`). The capture
  fixture passes with counters enabled: 6 oxc / 2 Boa, both Boa requests for-of
  (`forin-captures.log`).
- `git diff --check` and `scripts/agents.py check --path .` pass. The interrupted
  first for-in Test262 attempt is discarded; use the `*-final`/optimized logs.

## Remaining work and integrator selection

Lane-check Test262 directories: `language/statements/class/accessor-name-inst`,
`language/statements/class/accessor-name-static`, `language/expressions/call`,
`language/expressions/new`, `language/statements/for-in`,
`language/expressions/arrow-function`.

The focused `lexical-environments.js` assert selection still reaches Annex B
block-function rejection (bytes 6324..6482). The old class-capture for-in
rejection is gone; `tier0-class-field-captures.js` now reaches its existing
for-of rejection (bytes 105..407). Non-leaf eager children, super-calling eager
arrows, direct
eval native bodies, assignment destructuring and Annex B work remain.
Assert-on-all-tests and Boa removal have not been achieved. Run the standard
lane check before merging, particularly Zoo and the native request counters.
