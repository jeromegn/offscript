# Oxc native frontend: stage 3e, partial structural step

Parent: `025377d9`. Class implementation: `4f116af8`. Stage 3e is incomplete:
full-corpus `FERROSCRIPT_OXC_NATIVE_STATS=assert` does not pass. Preparation's
compatibility trees and roots still use Boa independently of native promotion.

## Implemented

Anonymous public-method classes with identifier/null heritage share an oxc setup
emitter between interpreted expression islands and promoted native bodies.
Names, strictness, class source descriptors, constructor arity, construct-only
checks, prototype links, home objects and accessors are preserved. Default
constructors use existing shared runtime factories; evaluated Function identities
remain distinct. Island children must already be selected tier-0 stubs. Guards
reject the complete island before mutation if an immediate child could compile
through Boa. Accepted variable lists contain only anonymous classes and
uninitialized identifier declarations; other lists retain the general path.

The class regressions cover base/derived/default/null constructors, super,
getter/setter and generator/async methods, names, descriptors, toString, surrogate
and numeric keys, an astral source prefix, and class values in object properties.

Statistics now also identify `fallback=child owner=… bytes=…`: an ordinary
creation helper could previously eagerly compile a Boa child while the body and
island assertion counters missed it. The stronger assertion rejects these too.
`oxc-native-eager-child.js` preserves this boundary as a behavioral regression.
Immediate class children remain stubs, but their existing outlining can still
materialize native grandchildren; this is not nested-body laziness.

## Measured compiler boundaries

Cold native caches, `FERROSCRIPT_OXC_NATIVE_STATS=1`, threshold 2:

| Selection | Native bodies oxc / Boa | Islands oxc / Boa | Eager Boa children |
| --- | ---: | ---: | ---: |
| tests/js, both optimization settings | 3,445 / 515 | 101 / 438 | 43 |
| base.js, compile-only | 0 / 0 | 1,044 / 567 | 0 |

The JS corpus passes all 760 cases with 8,291 interpreter entries and 3,960
native compilation requests, zero failures. These are cache-miss compiler
boundaries, not unique source functions. Base preparation covers 1,611 islands:
802 class islands now use oxc, alongside 242 regexp islands. Compile-only base
does not exercise native promotions during page execution.

Remaining island fallback counts, including both JS optimization settings:

| Kind / construct | tests/js | base.js |
| --- | ---: | ---: |
| 0 regexp contextual seam | 2 | 0 |
| 1 class expression | 32 | 0 |
| 2 object with methods/accessors/class values | 122 | 16 |
| 6 generator/async creation expression | 14 | 151 |
| 7 class declaration | 72 | 0 |
| 8 generator/async declaration | 40 | 0 |
| 12 class variable list | 120 | 306 |
| 13 class assignment | 2 | 91 |
| 14 tagged template site | 34 | 3 |

Largest JS body fallback sources: `tier0-iteration-handlers.js` (24),
`tier0-class-body-context.js` (22), `tier0-template-context.js` (18).
Largest eager-child sources: `oxc-catalog-layouts.js` (9),
`stack-overflow-recursion.js` (8), `lexical-environments.js` (6).
Logs and exact owner/range identifiers: `target/oxc-stage3e/*-final-stats.log`;
summary: `target/oxc-stage3e/counter-summary.json`.

## Validation

Encode-checked class-only regression passes the stronger assertion in both
optimization settings: 14 native requests, eight class islands, zero fallbacks.
The broader encode-checked class/native-island selection passes eight cases,
97 native requests. All three new regression files pass as ordinary modules in
both optimization settings; the full threshold-2 corpus passes as above.
A deliberate negative assertion rejects eager child owner 0, bytes 188..312.

Frozen-binary Test262 `language/expressions/class/method` and
`language/expressions/class/accessor-name-inst`: 77/77 variants pass in each
optimization setting at threshold 2. Broad class attempts were invalidated by
CLI relinking during integration-test builds; do not count them as completed
checks. They reported two preflight-unsupported variants of
`elements/fields-run-once-on-double-super.js`, requiring integrator comparison.
`scripts/agents.py check --path .` passes. No checkpoint/performance gates run.

## Cost, risks and next step

Class shape guards allocate nothing. Accepted plans own UTF-16 keys and small
shape records and die after outlining their owner. One extra oxc syntax parse
and wrapper copy per relevant owner currently supplies island facts; preparation
should eventually supply them from its existing catalog. Native class endpoints
are converted in one ordered scan. Constructor plans share source descriptors;
context wrappers get no unused class descriptors. No unit format changed.

Shared defaults avoid per-class default constructor code. Distinct constructors,
prototypes and methods still allocate on evaluation as required. Temporary
constructor/prototype/heritage roots are cleared after setup. No guest cache,
queue or growing history was added. No speed or resident-memory win is claimed;
Zoo, preparation time/output size and memory remain for integrator measurement.

Continue structural islands by remaining base count: variable lists (306),
async/generator creation (151), assignments (91), objects (16), templates (3).
Names, general heritage, fields/private elements, static blocks and native-only
children still reject this guarded class path. Then implement derived-constructor
arrow cells, nested-body laziness, and remaining whole-body exclusions.

Integrator Test262 directories: `language/expressions/class`,
`language/statements/class`, `language/expressions/super`,
`language/expressions/new.target`, `language/expressions/object`,
`language/statements/generators`, `language/statements/async-function`.
