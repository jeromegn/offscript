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

## Constructor closures and initializer hooks (continuation)

The continuation removes the blanket constructor-creation guard. Ordinary
closures use the existing creator ABI and lexical layouts. A derived constructor
allocates the existing native context cell only when it first creates
an arrow that borrows lexical this/super/new.target. Three slots suffice for
lexical reads; six are used only when an arrow in the constructor calls super(). Such arrows keep native
bodies for now; their creation borrows the cell, including its uninitialized-this
state. Interpreter this/super/return operations refresh from it, and direct
super calls publish the binding before initializing fields. No cell is allocated
for field-free constructors without contextual arrows.

Explicit constructors with instance elements keep one native initializer helper
per source constructor. It uses the class-side scope, preserves computed keys,
private environments, method brands and field order, and is shared by interpreted
and promoted bodies. The immutable creator index occupies a new four-byte
header word (36 bytes total). Creator metadata reserves kind 255 for these hooks,
separate from expression-island ordinals. A constructor-only descriptor flag
reuses packed bit 2, otherwise used only by globally named declarations; Function
strict bit 6 marks closures with extended initializer descriptors. An extra descriptor word on initializer-bearing constructors points directly
to the original bytecode record, so later unit linking cannot retarget their
hooks. Both flags survive
promotion without enlarging Function or introducing another Function wrapper.
The empty JSArgs singleton is reused. Native inline fields create a class-side Scope only when their code accesses
that environment. Borrowed initializer helpers also establish their own scope only when their
code accesses it. Private definitions/brands resolve directly from the class-side
parent, so literal public/private fields need no extra field Scope. Immutable
empty binding metadata is shared. No persistent AST or new unbounded cache is introduced.

The boundary fixture covers constructor closures retained across promotion,
lexical-this TDZ and post-super reads, nested arrows, lexical new.target and
super methods, arrow super calls without instance elements, escaped arrow super,
public/computed/private fields, private methods/brands, static private fields
and static blocks. It also exposed native base-field ordering and field-name
shadowing bugs: base fields now precede parameter defaults; field initializer
scope accesses resolve against a class-side environment rather than constructor
parameters/vars. Literal field initialization retains the shape-installation fast
path. These fixes apply with tiering off as well.

Private-name **accesses in function bodies** still use native fallback, as do
contextual native islands inside derived constructors. This continuation does
not add private-property opcodes, interpret field initializer expressions or
static blocks, change Scope storage, or expand general island granularity.
Arrow-super classes with instance elements retain the existing syntax-support
restriction in every mode. The positive-tier cache identity is v31. Final gate
and measurement receipts are recorded in tiered-execution.md at checkpoint.

A duplicate lowering of an initializer-bearing parsed constructor keeps its
second body native: computed-field hidden keys include the native constructor
name, so sharing the first initializer record would be incorrect. Its selection
entry is consumed on first use; ordinary duplicate bodies still share bytecode.
This guard adds no map, cache or recurring per-entry check.

Field compilation also shields constructor/derived-arrow frames from the
class-definition caller. A nested class instantiated before its enclosing
derived constructor calls super() has its own initialized field receiver;
field arrows must capture that receiver and lexical undefined new.target.
The boundary fixture covers this case with public/private fields.

The linked corpus found a field-environment integration regression in
with-statement.js. Inline fields now mark their class-side environment boundary
for the existing object-environment rewriter, which preserves that actual scope
operand and ignores constructor-only parameter shadows inside the boundary.
Static fields/blocks also shield the enclosing constructor's lexical-this frame.
These changes preserve the ordinary no-with fast path.

Initializer helpers expose a compiler-only ref.func/drop edge from their
constructor stub. This reuses the existing capture fixed point, including
children's precise free names, so delayed field references retain outer cells
without treating constructor parameters as field bindings or copying a lexical
layout. Shared stubs discard the edge after analysis; generic native code
eliminates its no-op pair.

The final integration merge includes template and suspension checkpoint
409f0490. Constructor-only flags moved to header bits 10/11; suspension keeps
8/9. Suspended-frame initialization remains inside its existing handler, while
base field initialization precedes parameter binding and uses the same cleanup
path. Every interpreter entry starts after the 36-byte header.

Final continuation checkpoint: semantic head 5fbebb94 incorporates integration
409f0490. The optimized class/with selection passes the off-vs2 equality gate
(6,378 / 6,406 variants, no lost prior passes); 308 library, 672 ordinary JS and
56 integration tests pass. The linked corpus passes 672 cases at each of
infinity and 2. Boundaries run both compiler variants at 0/infinity/2.
Default-off minimal/six Zoo outputs match 409f0490 byte for byte.

Repeated full-bootstrap cold load is 34.48G instructions / 3.67 s, still above
two seconds. Base.js compiles 511 source functions initially and one on tier-up,
with 2,972,647 native body bytes through load. Only five constructor contexts
remain blocked (69,951 overlapping native bytes), alongside 506 selection/
derived-arrow contexts (392,894 bytes). Creation/expression helpers are the next
large native compilation cost (9,262 bodies / 2,397,753 bytes). Zoo's worst
instruction increase is 4.408%, within 5%. Exact protocols, measurements,
remaining native boundaries and memory accounting are in the final class-context
section of tiered-execution.md and its linked JSON receipt. The full expanded
threshold matrix remains integration work under the lighter checkpoint rule.

## Remaining body contexts (third session, completed scope)

This continuation starts at integration 363b49c2. Private get/set/in bytecode
uses the existing private environment and brand helpers with immutable depth/slot
operands; calls and optional access preserve their receiver and short circuit.
Derived arrows share the native lexical-this cell, including its TDZ and escaped
super binding. Constructor islands borrow that cell when they need lexical state.
Declaration islands that observe new.target carry it in the same compact cell
while retaining their fourth ABI operand for the function var environment.

Context metadata is interned for one translation, then retained by the immutable
lazy Program only for contextual functions. Linking shares its optional map and
class layouts. The 33-byte function descriptors and 36-byte body headers stay the
same size; Program adds one optional Arc word. Positive tier descriptors use a new
version and a deduplicated context tail; legacy/default-off bytes retain their
format. Promotion parses small synthetic lexical wrappers rather than reparsing
the whole script or retaining an AST. Private field environments and closure cells
have ordinary reachability; no Function wrapper, per-private-access allocation,
new host crossing or global context cache is added. Scope storage and helper
compression remain outside this lane.

The first development actual-load census selects all 15,451 base.js source
functions, with zero syntax fallback categories and one subsequent hot tier-up.
This is a development result, not the final release receipt. Validation and exact
release instruction/native-byte costs will be recorded after the integration
merge and frozen-binary checkpoint.

Development conformance exposed private callables with no private body access:
their `#name` still needs normalization when the promotion parser uses an object
method shell. Ordinary method arrows borrowing super also need a syntactic shell
even when they bind a plain receiver, rather than a derived-this cell. Both cases
are covered by repeated-call fixtures. Promotion emits nested lexical shells in
one output allocation, and descriptor context JSON streams directly into the
existing output buffer. These avoid repeated function-text copies and a second
serialized context buffer. The positive cache family advances to v33.


Final semantic head **7ec5b267** merges integration **363b49c2** (already up to
date) before its checkpoint. All 15,451 base.js source functions interpret
initially; one tiers up during load. Zero source syntax blocker categories remain.
Base-attributed native bodies through load are 2,520,381 bytes, including native
helpers and 250 implicit constructors. Helper generation stays with load-costs.

The frozen release CLI passes the expanded optimized off/2 selection with
identical 7,235 / 7,263 passing variants, retaining the prior 24 runtime failures
and four unsupported variants. Both-variant linked corpus passes 674 cases each
at infinity and 2; 308 library tests, 674 ordinary JS cases and 56 selected
integrations pass. Boundary assertions cover selected private/constructor/arrow
spans, exact output, context wire round trips, actual entries/compiles and empty
register windows at 0/infinity/2. Full expanded threshold matrix remains open
under the lighter checkpoint rule. Seven default-off outputs match the integration
reference, so the user's release-perf waiver applies.

One-CPU default-full cold load is 31,627,720,174 instructions / 3.342 s (three
samples), against same-build eager 158,079,094,942 / 14.572 s. This is 8.284% fewer
instructions than the previous checkpoint's historical receipt, still above two
seconds. Zoo's worst instruction increase is 4.408%; every measured window has
zero interpreter entries and zero compilations. Complete numbers and limitations
are in [the receipt](benchmarks/tier0-classes-complete-2026-11-05.json) and the final
class-completion section of tiered-execution.md.

Actual Program size is 176 -> 184 bytes; Function remains 48 and suspended frame
80 bytes. The 506 base lexical contexts share one immutable layout, with a
3,073-byte wire tail and an optional immutable host map. Large encoded program
records retain this tail alongside that decoded map; logical table counts exclude
spare capacity and source/Script metadata. Existing class retention checks pass.
Tiered cold process peak spans 334.9–361.5 MiB, overlapping the earlier checkpoint;
no incremental RSS benefit or new exact steady guest-heap measurement is claimed.
Private layouts still materialize names before interning, private accesses walk
Scope/brand storage, and constructors with islands conservatively use six-slot
cells. These remain costs rather than measured bottlenecks in this workload,
which contains no private body contexts. Cell allocation is delayed until the
contextual creation/island executes. No new per-private-access allocation,
Function wrapper, host crossing, Scope scheme or unbounded context cache.
