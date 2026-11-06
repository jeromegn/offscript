# Oxc native frontend: merged-head repair and body lowering

Branch: `agent/oxc-frontend`; session base `659321c7`.
Strategy: body tier-up only. No further native-island migration this session.

## Repair checkpoint

- Merged lazy-emit `5c355ec8` as `ea7dfc65`, resolving the cache identity.
- `0a9e004a` fixes duplicate mapped parameters: oxc omitted the Scope operand
  of `fs_finish_mapped_arguments`, producing invalid Wasm when lazy emission
  finally promoted `duplicate` in `oxc-native-lowering.js`.
- The full independent inf run exposed one more eligibility hole:
  `using-in-for-head.js`, both optimization settings. For-head declarations
  bypass the statement visitor; resource declarations now reject deferred
  placeholders and keep ordinary eager eligibility, rather than compiling
  natively on first call.
- Repair cache identity v55; body migration cache identity v56. No runtime ABI
  or serialized record layout change.

Repair validation (`target/body-fallback/`):

- Full linked corpus: 794 cases at inf and 794 at 2, zero failures.
- Full library: 346 passed, 20 ignored, zero failures.
- Full independent corpus: 794 cases per threshold, zero regressions;
  four unchanged off/tiered `with` failures per run. Inf verifies zero
  first-call native compilations. The final inf rerun includes the resource
  eligibility repair; focused eligibility checks also pass at inf and 2.
- The focused duplicate-parameter regression passes in both optimization modes.

## Body changes

- Try/catch/finally lowers directly from oxc, with lexical-environment restoration
  on abrupt exits and completion-aware finally lowering. Protected returns do
  not use self tail calls. Destructuring catches retain the general fallback:
  their binding instantiation needs a separate TDZ plan.
- Lexical arrows use the existing constructor-cell ABI for this/new.target/super.
  This cells are shared through nested arrows and parameter defaults; derived
  initialization is published back to saved closures. Arrow super calls share
  the same AST-independent lowering as Boa, including constructor-hook metadata,
  reentrant initialization checks and argument ordering.
- Supported native children, including derived constructors with arrows, lower
  eagerly through oxc. Lexical new.target no longer rejects an entire owner.
  Metadata decoding is done once per invocation only when required.
- Super receivers are checked before computed keys and cached in a local for
  property access/calls. This uses ordinary instructions on both encoding paths.
  Super argument values survive suspension; completed argument buffers and
  spread temporaries are cleared.

## Body validation

- Final encode-checked linked selection: 18 cases / 250 promotions, zero failures;
  240 bodies oxc / 10 Boa. Includes new `oxc-native-body-context`, existing
  `oxc-native-class*`, `oxc-native-object*`, `tier0-class-body-context`, and
  `oxc-native-lowering`, threshold 2, both optimization settings.
- New fixture: 2 cases / 36 promotions, every promoted body uses oxc. It covers
  catch scope/retained closures, return/finally overrides, nested new.target,
  this before/after super, repeated super calls, parameter-default arrows,
  eager nested constructors, fields with direct super, and async arrow super
  calls with argument suspension. The pre-existing async-creation island still
  uses its general fallback; whole-fixture strict island assertions do not apply.
- Existing selection: 16 cases / 214 promotions, zero failures; 204 bodies oxc,
  10 Boa. The original 24 body fallback cases drop to 10 (12 sites to 5).
- New fixture also passes ordinary whole modules and independent units at inf
  and 2, in both optimization modes; independent inf checks zero promotions.
- Test262 threshold 2: `language/statements/try` and
  `language/expressions/super`, 570/572 passing in both optimization settings.
  Both `try/completion-values.js` failures reproduce with tiering off with the
  identical `39` versus `undefined` diagnostic. Optimized selection rerun after
  the final conservative catch guard.

## Zoo recheck

Final-source release probe, CPU 4, median of three instruction samples,
linked eager versus linked threshold 2, setup subtracted:

| Benchmark | Threshold-2 instruction delta |
| --- | ---: |
| raytrace | -1.564% |
| richards | -0.058% |
| deltablue | +0.392% |

All meet the +5% limit. Raw results: `target/body-fallback/zoo-final.json`.
This is the focused steady-state check, not the integrator's compile/size gate.

## Cost and remaining work

No new persistent cache or retained AST. Catalog flags are reused rather than
rescanning arrow bodies; the nested-constructor super-cell vector is allocated
only for owners containing nested derived constructors and dies with compilation.
Most functions gain no runtime locals or allocation. Lexical new.target is read
once; super receiver decoding is reused within each reference. This-only derived
arrow cells are materialized on demand; constructors whose arrows can call super
keep the existing six-slot cell and refresh protocol. Spread super calls still
build a temporary Array and copy its elements into JSArgs; ordinary fixed-arity
super calls use JSArgs directly. Resident memory and preparation savings were
not measured; no reduction is claimed.

Five body fallback sites remain in `tier0-class-body-context.js` (two cases each):

- id 4, Derived constructor: nested class with a static field.
- id 23, Fields.operations: optional/private operations and assignment patterns.
- id 27, Fields.outer: nested named class with private fields/accessors.
- id 30, IslandSuper constructor: contextual complex heritage and static field.
- id 33, classTarget: new.target in nontrivial class heritage.

Next: port those body shapes through an engine-owned class/private plan; retain
fallbacks until complete guards and instantiation semantics exist. General eager
Boa child paths and independently lazy native nested bodies remain. No island
coverage claim is made for the preparation path being replaced by prep-no-boa.

Integrator directories: `language/statements/try`, `language/expressions/super`,
`language/expressions/arrow-function`, `language/expressions/new.target`.
