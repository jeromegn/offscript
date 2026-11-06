# Guarded oxc native lowering (stage 3c)

Parent: `9a29d1f6`. Native compiles share `units::compile_lazy_unit` for
synchronous, background and first-call requests. Guard rejection precedes IR
mutation and retains the catalog-owned Boa compatibility path. Preparation is
owned by the prep-no-boa lane and is unchanged here.

## Parameters and binding patterns

Direct native lowering now accepts recursively nested object/array binding
patterns in var/let/const declarations, loop heads and formal parameters;
defaults, computed property keys, object/array rest and rest parameters.
Assignment destructuring remains guarded out.

Defaults test undefined only, preserve inferred names and initialize formals
left to right. Parameter expressions predeclare every formal's TDZ cell; their
closures retain that parameter Scope. A separate body Scope and the existing
body-var hoisting marker give same-named vars independent copied cells and keep
body declarations invisible to defaults. Literal-only identifier defaults and
rest-only formals retain the ordinary single-Scope call path. Non-simple
arguments objects are unmapped. Catalog facts decide implicit arguments and
captures, including arrows in defaults.

Object patterns evaluate their receiver once and require object-coercibility,
including empty patterns. Repeated named gets use the original receiver. Only
patterns with rest and selected properties allocate exclusion arrays; computed
keys are converted once, with symbol identity preserved. Numeric keys use JS
ToPropertyKey rather than Rust formatting. Lone surrogate keys use complete
UTF-16 and remain distinct from escaped spelling.

Array patterns reuse the native compiler's IteratorStepValue and IteratorClose
helpers. Elisions skip value getters; exhausted iterators stay exhausted. Rest
consumes into a fresh dense Array. Cleanup preserves throws over close failures
and releases iterator/value/rest roots. Only array patterns add cleanup try
regions. Object and scalar bindings stay straight-line. Lexical capture plans
and per-iteration copying now enumerate all recursively bound names.

## Class body requests

Direct lowering supports base/derived constructor bodies, class field hooks,
accessors, super-property reads/writes/updates/calls, private reads/writes/calls,
brand checks and ordinary new.target. Private declarations are validated in the
existing contextual shells; only the selected function subtree is lowered.
Catalog offsets select its capture/closure plans. Private slot/depth metadata
uses the existing class environment ABI and is restored at the compile boundary.
Derived bodies reuse initialized-this guards and return validation; super calls
check duplicate binding after superclass effects and run the field hook after
successful binding. Ordinary functions nested in constructors get their own
this context. Derived-constructor arrows and lexical new.target arrows retain
the general cell-based path. Class creation and initializer islands remain Boa.

## Existing direct coverage

Lexical environments, ordinary nested closures/arrows/declarations, mapped
arguments for simple formals, source/arity/name metadata and lexical this keep
the stage-3b behavior. Captured cells use Scope storage; uncaptured lexicals use
compact renamed keys and localization. Named-expression creation uses the
existing immutable self-name environment. Native children are still eager
within an accepted parent.

The supported ordinary expression/statement grammar includes primitive,
lone-surrogate and regexp literals; if/while/three-clause for; return/throw;
arithmetic, comparison, bitwise, logical, conditional, sequence and unary
expressions; property reads and identifier/named writes/updates; scalar calls up
to six arguments; primitive computed writes. Ordinary strict returns retain
guarded tail calls. Regexp islands use oxc literal plans and a shared emitter;
other structural islands retain Boa.

## Cost and lifetime

Accepted requests avoid Boa parsing, structural collection, scope projection and
a second reference analyzer. Rejected requests still pay the oxc parse/support
walk; accepted ones pay semantic/catalog construction. Pattern traversal is
linear in the current AST. Borrowed name vectors exist only during declaration
or formal planning. No AST, source copy, cache, queue or retained collection is
added. Scope cells, argument snapshots, iterator records, rest results and
exclusion arrays remain real runtime allocations; generated cleanup code and
parser arenas remain compile-time costs.

Literal defaults and rest-only lists add no parameter/body Scope allocation.
General defaults conservatively use separate parameter/body Scopes, including
bodies with no vars. Reducing that allocation is a remaining optimization.
No RSS, instruction, output-size or runtime-speed improvement is claimed.
Checkpoint performance measurements belong to integrator lane-check.

## Validation and coverage

`tests/js/oxc-native-patterns.js` exercises parameter TDZ, default closures,
body-var copying, hidden body names, unmapped arguments, inferred names,
recursive patterns, computed-key order, rest, block captures, loop captures,
var hoisting, empty object errors, surrogate/numeric keys and abrupt close.

Static audit uses the production guard without executing Wasm. After patterns:
- tests/js: 2,552/4,350 (58.7%); islands 25/216.
- base.js: 8,368/15,451 (54.2%); islands 242/1,611.
- Previous checkpoint: tests/js 2,453/4,306; base.js 8,160/15,451.
After class bodies: tests/js 2,836/4,393 (64.6%), base.js 8,674/15,451
(56.1%); island counts unchanged. Derived-arrow eligibility now follows the
nearest non-arrow owner, matching the production contextual-cell guard.

Focused threshold-2 corpus: 2 cases (both optimization settings and text
encoding), 70 body requests = 56 oxc + 14 Boa; 4 islands = 0 oxc + 4 Boa;
zero failures. Ordinary unoptimized regression passes. Test262
`language/expressions/function/dstr`: 372/372 at threshold 2 with each
optimization setting.
Pattern/class combined threshold-2 corpus: 4 cases, 124/152 body requests
through oxc, 28 Boa; 0/4 islands; no failures. Both optimization settings and
text encoding checked. Class ordinary regression passes. Test262 super and
class private-methods: 194/194 variants with each optimization setting.
Logs: `target/oxc-stage3c/` (untracked).

An initial invocation put the filter before the agent wrapper's `--`, causing
unrelated ignored diagnostics to run and fail for missing measurement inputs.
Correctly filtered reruns are `patterns-focused.log` and `coverage.log`.

Full tests/js execution and base.js execution counts, Zoo and preparation
comparisons are reserved for integrator lane-check under the instruction not to
run checkpoint gates here. Enable `FERROSCRIPT_OXC_NATIVE_STATS=1`; its totals
are request counts, not syntax-category or execution-frequency breakdowns.

## Remaining stages and gate selection

Next: generator/async suspension, then remaining island kinds; make nested
native bodies lazy where cheap. Derived arrows still need contextual cells.
Dynamic scope, Annex B, arrays/objects/templates, optional chains, spread/new,
switch/labels/break/continue and try/finally still need direct lowering. General
computed writes need a shared once-only ToPropertyKey plan.

Integrator Test262 selection: `language/expressions/function/dstr`,
`language/expressions/function` (default/rest cases),
`language/statements/variable/dstr`, `language/statements/{let,const,for}/dstr`,
`language/expressions/arrow-function`, `language/expressions/super`, and
`language/expressions/class/elements/private-methods`.

Tiering-off, remaining guarded fallbacks, script/module roots and dynamic native
consumers still use Boa. The shared native name-key encoder uses its interner.
Stage 3c and removal of Boa are not complete.
