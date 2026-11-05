# Tier 0 class/context lane

This lane starts from `f48a8487` and owns class and super execution. It does
not change Scope storage or native-island granularity. Tiering stays opt-in.

The first checkpoint interprets super property reads, calls, writes, compound
assignments and updates in ordinary methods, plus explicit field-free base and
derived constructors. Class definitions still use the existing native creation
islands. Their heritage, computed names, accessors, static blocks, private names,
brands and field initialization retain native evaluation order. Constructors
with instance fields, private elements or contextual closure creation stay native;
regexp literal helpers are supported. Arrows
borrowing derived-this/new.target state also retain their prior fallback.

A method uses its existing Function home object, which the call protocol saves
and restores on reentry. The bytecode calls the existing receiver-aware super
helpers. Computed references save GetSuperBase before key conversion/RHS effects;
compound references convert a key once before reading. Calls preserve `this`,
including optional and parenthesized calls. Promotion parses method text in an
object wrapper and keeps the original closure/home object.

Constructor bytecode keeps an initialized-this flag in a Wasm local, validates
`this` before computed-key evaluation, saves the superclass before evaluating
arguments, calls the existing metadata/receiver helpers, and checks a second
BindThisValue only after superclass construction. A distinct return opcode
validates derived completion after finally cleanup. Super calls with spread use
the ordinary iterator path. No constructor call becomes a proper tail call.
Base and derived batches use separate kind tags in previously unused descriptor
bits; legacy descriptors retain their bytes. Derived bodies parse inside a
synthetic class and use the existing native derived-return lowering on promotion.
The parser now records explicit constructor method spans; Function.toString still
uses the complete original class source. Positive tier cache identity is v19.

## Cost and lifetime

Bytecode and method/constructor context classification happen once per source
function. Constructor-kind lookup is a temporary script-owned map, discarded
with the oxc arena. Super named reads carry a canonical name offset and reuse
native runtime helpers; they do not materialize keys or descriptors per read.
Saved bases/keys/arguments use the bounded register table. No new cache, host
crossing, Function wrapper, Scope or heap context cell is allocated per method
or constructor entry. Super construction retains the same argument-array,
receiver and constructor-metadata work as native construction. Spread and
property-key coercion retain their semantic allocations. The extra interpreter
locals and handlers are fixed shared-runtime/code cost; measurement must count
that separately from the reduction in program native bodies.

Constructor closures and field hooks are deliberately a later checkpoint.
Plain nested functions may fit the existing creator ABI after capture validation;
this checkpoint has not enabled them. Arrows borrowing constructor state need
the native derived-this cell, while instance fields/private brands need per-class
initializer hooks and correct per-super-call timing. This checkpoint does not claim full class coverage.

## Validation

Completed results and the exact full-run/failure-rerun composition are in the
final class/context section of `tiered-execution.md` and its JSON receipt. The
full expanded off/0/infinity/2 Test262 matrix was not run under the user's lighter
checkpoint rule. Scratch and logs are under
`target/tier0-classes/` in this worktree.

The first broader boundary run exposed a pre-existing eager field-capture bug:
`for (let i = 0; i < 3; ++i) classes.push(class { field = i; })` produced
`3,3,3` at threshold 0 and in the saved pre-lane CLI. Boa's scope collector
already creates a function scope for each field initializer, but its escape
visitor did not enter it. Entering that existing scope marks delayed references
as captures and selects the existing general lexical-loop path. This adds no
Scope storage mechanism or fallback granularity. Ordinary loops retain their
fast path; captured class fields now pay the required per-iteration environment
cost. The focused linked corpus (class fixtures plus statement islands) passes
8 cases at threshold 2, with 130 interpreter entries / 104 compilations.

An initial development Test262 run is not a checkpoint receipt: the off run
rejected a binary hash change during iteration and its paired 2 run was stopped.
Final runs must use a frozen binary snapshot and fresh reports.

The default library gate found one stale fallback assertion from before syntax-b:
`tier0-factory-native-child.js` used only handlers and regexp to force its child
native, and those are already supported at `f48a8487`. The fixture now includes
an unused-property delete to retain its intended native-child boundary; its exact
stdout is unchanged. The 304 other library tests passed, including the expanded
class boundary test. The corrected assertion will be rerun directly.

Default-off minimal and all six Zoo Wasm hashes match the **recorded f48a8487
integration hashes** exactly. The cloned target's initial binary is an older seed
whose hashes match the historical lexical reference (63 bytes smaller), so it is
not a matched f48a8487 reference compiler. This checkpoint uses the preserved
integration output hashes for the explicit byte-identity/perf-waiver rule and
uses its own release-configured CLI for both eager and tiered timing controls.

The shipping paired class selection found anonymous-class name regressions in
method destructuring defaults. `apply_target` bypassed `named_expr`, so syntax-b
could construct a class with an empty name in those contexts. Default targets
with an inferred binding name now use the existing `named_expr` guard and native
fallback. This preserves naming before static initialization without introducing
a new island or changing Scope storage. The cache identity advances to v19.
The full frozen-binary selection is retained and its nonpassing files will be
rerun against this correction; the final receipt must identify that composition.

The first cold-load attempt (before v19) found a class-lowering assumption:
constructor lookup selected the last function inserted into the module. A
field-free interpreted constructor containing a regexp emits a native literal
helper after its stub, so the class evaluator tried to initialize the helper as
the constructor and panicked at its prologue marker. Constructor lookup now uses
the first translated function for that constructor, which remains stable when
helpers are emitted. The constructor regression includes this literal-helper
case. Failed cold attempts are retained as diagnostic scratch, not gate samples.

The final retention audit clears the new superclass constructor, receiver and
result temporaries on caught JS exceptions, alongside the existing temporary
argument-array clear. Initialized-this state and the actual receiver remain live;
abandoned superclass-call temporaries no longer remain roots until the frame
returns. This is a code-level lifetime correction, not a measured RSS claim.
