# Oxc native frontend: stage 3e, structural class step

Parent: `025377d9`. Stage 3e remains incomplete. Preparation still owns Boa
compatibility trees; this lane replaces native body/island emitters in stages.

## Implemented

Anonymous public-method classes with identifier/null heritage now share an oxc
setup emitter between interpreted expression islands and promoted native bodies.
The path preserves class names, strictness, source descriptors, constructor
arity, construct-only checks, prototype links, home objects and accessors.
Default constructors use existing shared runtime factories. Creation identities
remain distinct. Island children must already be selected tier-0 stubs; a guard
rejects the whole island before mutation if any child could compile through Boa.
Accepted variable-list islands contain only anonymous classes and uninitialized
identifier declarations. Unsupported lists retain the general path.

The new regression covers base/derived/default/null classes, super dispatch,
getter/setter and generator/async methods, names, descriptors, toString, lone
surrogate keys, numeric keys and an astral source prefix. A second regression
covers inferred class names in computed/static object properties.

## Validation so far

Threshold-2 class-only regression with encode checking and cold native cache:
both optimization settings pass; 14 native requests and eight class islands,
all oxc, zero fallbacks. The encode-checked class/native-island selection passes
eight cases, 97 native requests, zero failures. Whole-module unoptimized class
regression passes. Logs: `target/oxc-stage3e/`.

Full requested corpus counters and Test262 class selection are running; final
results will replace this paragraph before handoff. No checkpoint gates run.

## Cost and lifetime

Class shape guards allocate nothing. Accepted class plans own UTF-16 keys and
small shape records only, and die after outlining their owner. One extra oxc
syntax parse per owner with relevant island requests currently supplies those
facts; this should eventually be supplied by preparation's existing catalog.
Native class source endpoints are converted in one ordered scan, and descriptors
are shared with constructor plans. Context wrappers get no unused descriptors.

Shared defaults avoid per-class default constructor code. Repeated evaluation
still allocates distinct constructors, prototypes and methods as required.
Temporary constructor/prototype/heritage roots are cleared after setup. No cache,
queue or growing guest history was added. Promoted native children are still
compiled eagerly. These are code-path observations, not measured speed/RSS wins.

## Remaining work, in requested order

Finish structural islands: general class names/heritage/fields/private elements,
static blocks, mixed variable initializers, class assignment/declaration,
objects with methods or class values, async/generator creation/declarations and
tagged templates. Then derived-constructor arrow cells, nested-body laziness,
and remaining body exclusions. Full-corpus `STATS=assert` is not yet achieved.
Tiering-off, roots and other dynamic consumers also retain Boa independently.

Integrator Test262 directories: `language/expressions/class`,
`language/statements/class`, `language/expressions/super`,
`language/expressions/new.target`, `language/expressions/object`,
`language/statements/generators`, `language/statements/async-function`.
