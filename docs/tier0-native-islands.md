# Tier 0 native islands

This lane starts at lexical checkpoint `44e1c31d`. Scope storage already
separates binding count from temporary-register count. The new regression
matches the outer bootstrap's 6,547 captured bindings and checks escaped
cells across an interpreted parent and its later native tier-up.

Native islands borrow the existing lexical Scope, function var Scope, receiver
and argument vector. They do not create a JavaScript wrapper Function, copy
arguments, enter the host, or consume an additional JavaScript call-budget entry.
The interpreter uses the existing declaration-island ABI and dispatch opcode.
A unit-local binding helper assigns explicit undefined-valued var initializers
and skips declarations without an initializer; it is shared by declaration
patterns and the new islands. Class static blocks retain native var hoisting
within their own scope.
Positive-tier cache identity advances to v15; tiering off and threshold zero
retain their compiler path and bytecode remains opt-in.

The frontend selects maximal islands by construct kind and direct-body ordinal.
Both AST walks stop at nested function bodies, declaration-pattern islands, and
other maximal native islands. The selector requests only helpers used by the
emitted bytecode. Heritage/computed class names execute in the borrowed frame;
constructors, methods, private fields and initializers retain native lowering.
Ordinary child functions remain independently eligible for bytecode. Immutable
parent layouts are shared across helpers and creation sites, with indexed
source-site lookup rather than scanning all creation sites for each child.

Expression boundaries cover regexp literals, classes, object methods/accessors,
object/array/call/new spread, and creation of async/generator children. Class
lexical bindings are predeclared in the interpreter's function/block layouts.
Suspending children retain native bodies; creating one does not require caller
suspension. Statement boundaries cover try/catch/finally, for-of and for-in when
completion stays within the helper. Returns, outward branches, with, for-await,
and block function declarations retain the whole-function fallback. Catch/var
shadowing also retains that fallback. Anonymous-class naming contexts use the
containing declaration, assignment or object literal so inference precedes
static initialization and static name overrides keep their native order. Constructor
metadata and suspension in borrowed expressions retain that fallback too.
These restrictions deliberately preserve native finally/iterator closing and
avoid inventing a second completion protocol at this checkpoint.

Per-site helpers and bytecode live for the unit/Store lifetime. Calls add no
bridge-owned allocation; the native construct keeps its normal semantic
allocations. Scope roots, cleanup and captured-cell retention follow the lexical
checkpoint. Native helpers still contribute native compilation work and code
size; interpreting their parent alone is not a claim that all its source code
has become bytecode.

Validation and measured coverage are recorded in docs/tiered-execution.md when
this checkpoint is gated.

Integration with syntax-b (`086952d8`) replaces spread, for-of, handlers and
destructuring islands with that lane's bytecode. Creation walkers visit
interpreted patterns and parameter defaults in the same order. Remaining
islands cover class naming/definitions, methods/accessors, regexp, suspending
child creation and safe self-contained for-in statements. The merge retains
syntax-b's handler cleanup, parameter TDZ metadata and catch-var writes; the
bytecode-size bound also applies before island dispatch. Positive-tier cache
identity is v16. The shared iterator-elision helper from syntax-b changes
default-off whole-module output by 63 bytes in each of the minimal/six Zoo
programs; byte identity against the lexical checkpoint is therefore false.
The user explicitly deferred the merged correctness matrix and suites and
requested cold-load and Zoo instruction measurements only.

Returned native spread calls use ordinary return emission in non-strict code.
Strict returned spread calls retain the native enclosing function because a
helper cannot tail-transfer its interpreted caller. The regression compares strict spread recursion through native fallback and
verifies the method receiver on non-strict returned spread calls. Native spread
tail recursion still has its existing call-depth limit; this checkpoint does
not claim to add that missing native optimization.

Capture planning includes deferred instance-field initializers. A single script
walk collects their resolved symbols; body emission borrows that set. It excludes
static initialization and computed keys that execute immediately. Class private
self-name references belong to the native class environment, so they do not keep
an unused mutable outer class binding alive. The expanded heap probe covers a
large static buffer reachable only through such an otherwise unused class.

The matched standalone heap control retains 323,240 bytes for both 1-byte and
64-KiB unused static buffers at infinity. Eager native execution retains 332,456
versus 1,380,904 bytes; threshold 2 retains 332,032 versus 1,314,952 bytes. Thus
interpreter cleanup releases the buffers, while 15 of the 16 promoted native
factory calls retain their native root lexical class cells. The native control
retains all 16. Extending native lexical-cell cleanup or separating captured-only
environments is broader remaining work; these are post-GC guest heap figures,
not RSS. The existing return/throw/mapped-arguments heap assertion is unchanged.
