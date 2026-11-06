# Guarded oxc native lowering (stage 3c)

Parent: `9a29d1f6`. Synchronous, background and first-call native compiles share
`units::compile_lazy_unit`. Guard rejection precedes IR mutation and retains the
catalog-owned Boa compatibility path. Preparation is owned by prep-no-boa and is
unchanged here. Stage 3c and removal of Boa are not complete.

## Implemented categories

1. `38de61e2`: Recursive object/array binding patterns in var/let/const, loop heads
   and parameters; defaults, computed keys, object/array rest and rest formals.
2. `e8839906`: Base/derived constructor bodies and field hooks; accessors;
   super-property reads/writes/updates/calls; private reads/writes/calls and brand
   checks; ordinary new.target. Private context shells are validated but only
   the selected subtree is lowered. Catalog offsets select its closure plans.
3. `ce80e1b5`: Generator, async and async-generator roots/nested bodies;
   yield/await and sync/async delegation through existing coroutine transforms.
4. Literal/creation paths: arrays with holes/spread, objects with methods,
   accessors/spread/prototype setters, templates, construction through the shared
   runtime helper and calls beyond six arguments through JSArgs. This extends
   whole-body lowering; remaining structural island construction still uses Boa.

Defaults test undefined only, preserve inferred names and initialize formals
left to right. Parameter expressions predeclare every formal's TDZ cell. Their
closures retain that Scope; independent body vars receive copied parameter
values through the existing hoisting marker. Literal-only identifier defaults
and rest-only lists keep one Scope. Non-simple arguments objects are unmapped.

Object patterns evaluate their receiver once and require object-coercibility,
including empty patterns. Repeated gets use the original receiver. Exclusion
arrays exist only for rest with selected properties; computed keys convert
once, preserving symbols. Surrogate keys use full UTF-16. Exact small integer
keys are interned at compile time; unusual numeric keys use JS ToPropertyKey.
Array patterns reuse IteratorStepValue/IteratorClose: holes skip value getters,
rest creates a fresh Array, and cleanup preserves throws over close failures.
Only array patterns add cleanup try regions. Loop-cell copying enumerates all
recursively bound names. Assignment destructuring remains guarded out.

Derived bodies reuse initialized-this guards and return validation. Super calls
check duplicate binding after superclass effects and initialize fields after
successful binding. Nested ordinary functions have independent this contexts.
Derived-constructor arrows and lexical new.target arrows keep the general path.
Class creation and initializer islands still construct Boa ASTs.

Suspension uses the existing function-kind decorators and completion protocol.
Async parameter failures reject. Only suspending functions spill evaluated
binary/compound/binding operands and computed receivers into snapshot locals;
ordinary functions keep their stack path. Generator lexical cells respect the
backend's no-localization rule; async frame locals remain opt-in. Completed
delegation records and coroutine call temporaries release their roots.

Literal methods reuse catalog source/arity/capture facts and runtime definition
helpers for inferred names, home objects, constructibility and property flags.
Fixed arrays allocate backing storage once and cache its pointer while filling;
spread arrays use existing iterator append helpers. Named properties avoid key
wrappers; one computed-key temporary is created on demand per object. Templates
convert substitutions in source order and concatenate once; substitution-free
templates create no parts array. Completed literal temporaries are cleared.
Construction currently uses the shared general tier-0 helper, rather than Boa's
per-site native constructor cache: runtime performance needs integrator gating.

Existing stage-3b environments/ordinary closures, mapped simple arguments,
source/name metadata, scalar operators, reads/writes, if/while/for and guarded
strict tail returns remain supported. Captured cells use Scopes; uncaptured
ordinary lexicals use compact renamed keys. Regexp islands use oxc plans and a
shared emitter. No native child body is made lazy in this session.

## Cost and lifetime

Accepted requests avoid Boa parsing, structural collection, scope projection and
a second reference analyzer. Rejected requests pay the oxc parse/support walk;
accepted ones pay semantic/catalog construction. Temporary plans, borrowed name
vectors and parser arenas die with the compile. There is no new process cache,
queue, retained AST or source copy. Runtime Scope cells, argument snapshots,
iterator records, literal/rest storage and exclusion arrays remain allocations.
Coroutine spills and cleanup add locals/code; ordinary operand paths are kept.
General defaults conservatively allocate separate parameter/body Scopes even
when the body has no declarations; reducing that is a remaining optimization.
No RSS, instruction, output-size or runtime-speed improvement is claimed.

Eager native children remain a code/preparation cost. Reusing the shared lazy
factory requires linked descriptors carrying its lazy ID (read at site+16) and
a child-to-program index; current native source sites carry no lazy ID. This is
more than replacing an eager call with a stub and is deferred.

## Validation and coverage

Static audit uses the production guard without Wasm execution. Added tests
change the denominator. Islands remain 242/1,611 for base.js.

| Category | tests/js bodies | base.js bodies |
|---|---:|---:|
| Parent | 2,453/4,306 (57.0%) | 8,160/15,451 (52.8%) |
| Patterns | 2,552/4,350 (58.7%) | 8,368/15,451 (54.2%) |
| Classes | 2,836/4,393 (64.6%) | 8,674/15,451 (56.1%) |
| Suspension | 2,956/4,420 (66.9%) | 8,716/15,451 (56.4%) |
| Literals/creation | 3,846/4,444 (86.5%) | 11,729/15,451 (75.9%) |

tests/js island eligibility is 25/221 at the final checkpoint. Native stats
count actual cache-miss requests, not execution frequency or syntax categories.
Focused threshold-2 corpus observations (both optimization settings and text
encoding, zero failures; body counts are oxc/total): patterns 56/70, 0/4 islands;
patterns/classes combined 124/152, 0/4 islands; suspension 34/44;
literals/suspension combined 74/78, 0/10 islands; previous three regressions
under the literal guard 190/196, 0/12 islands. Logs: `target/oxc-stage3c/`.

Each new regression passes as an ordinary unoptimized module. Test262 at
threshold 2 with both optimization settings: function/dstr 372/372, super +
class private-methods 194/194, generators + async-function 707/707. Object +
array: 2,356/2,356 with each optimization setting. Final four-regression
threshold-2 run: 8 cases, 222/230 oxc bodies, 8 Boa; 0/14 islands; zero
failures. Literal inf selection: 2 cases, zero native compilations/failures.

Full tests/js and base.js executed/fallback counts, Zoo and preparation
measurements are reserved for integrator lane-check under the instruction not
to run checkpoint gates here. Enable `FERROSCRIPT_OXC_NATIVE_STATS=1`.

## Remaining work and integrator selection

Next: remove remaining structural island construction through Boa, derived
arrow cells, nested-body laziness, assignment destructuring, optional chains,
call/construct spread, classes as expressions/declarations, dynamic scope,
Annex B, switch/labels/break/continue and try/finally. General computed writes
need a shared once-only ToPropertyKey plan. Tiering-off, script/module roots,
dynamic native consumers and the name-key interner also still use Boa.

Test262 selection: `language/expressions/function/dstr`, default/rest cases in
`language/expressions/function`, `language/statements/{variable,let,const,for}/dstr`,
`language/expressions/{arrow-function,super,generators,async-function,async-generator}`,
`language/expressions/class/elements/private-methods`, and
`language/expressions/{object,array,template-literal,new}`.
