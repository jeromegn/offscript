# Tier 0 iteration, completion and pattern lane

This lane starts at integration head `28abd984`. Scope storage and native-island
outlining remain owned by the parallel outer lane. The one required creation
collector adjustment walks interpreted declaration patterns and parameters so
closures in defaults receive the existing creation helpers. It no longer
requests declaration islands for these now interpreted patterns.

The implementation uses compact bytecode and existing runtime helpers. For-of
caches `next` once, gets values with the existing intrinsic fast paths and
installs a close handler only after a successful step. Exhaustion, or an
exception in next/done/value, does not close. A local continue retains the
iterator; break, return, throw and branches to outer labels close it. Lexical
RHS evaluation has a TDZ Scope and each iteration has a fresh lexical Scope.
Async iteration remains native.

A handler occupies three registers: enclosing handler address, enclosing
handler slot and saved Scope. The dispatch loop catches JavaScript exceptions,
unwinds lexical Scopes and transfers to bytecode. Exceptions from native
callees use the same path. Handler state allocates no guest wrapper or dynamic
stack. Compile-time cleanup records emit scope unwinding, handler removal and
finally/iterator cleanup on abrupt completion. Finally can replace a pending
return, exception or branch. Calls under cleanup retain their ordinary frame.
The compiler duplicates finalizer bytecode on abrupt exits; code-size growth
must be measured and bounded by the existing function/register fallback.

Spread uses the runtime's geometrically growing dense array builder. Calls
bulk-copy its elements into JSArgs and detach the builder with the existing
helper. Object spread reuses CopyDataProperties. Rest parameters allocate only
the observable array; destructured rest parameters reuse the pattern emitter.
No fixed-arity argument wrapper is added to ordinary calls.

Array patterns cache the iterator next method and a completion flag. References
are evaluated before stepping; defaults run only for undefined. Closing
preserves throw precedence. Elisions do not read a user result object's value
getter; a small shared native/interpreter helper corrects the old native
pattern path's unconditional IteratorStepValue. Object patterns convert keys
once and allocate an exclusion array only with object rest. Assignment patterns
preserve the original RHS result, reference order and anonymous default names.
Non-simple parameters predeclare parameter TDZ bindings and receive unmapped
arguments. Defaults requiring a separate body environment conservatively stay
native; the shared-Scope subset must not expose hoisted body bindings through
parameter defaults. Eval/with, suspension and class contexts retain fallback.

Cost model: preparation and static handler metadata are once per function;
iterator steps and dispatch are per item. Existing intrinsic iterator fast
paths avoid result objects where legal. New live roots are bounded by the
512-register/function and 65,536-register/store limits. EndHandler clears its
three saved roots; exhausted/closed iterators, next methods and pattern
builders are cleared after use. All frame windows clear on pop. Bytecode,
layouts and sites live for the unit lifetime, including after tier-up.
Temporary roots in interrupted expressions and completed builders still need
a final retention audit. No new host crossing, guest cache or queue is added.

Development and final gate results will be recorded here and in
`tiered-execution.md`. Scratch and logs are under `target/syntax-b*`.

Development checks: the two new exact-output fixtures run at thresholds 0,
infinity and 2 in both compiler configurations, with actual interpreter entry
and host tier-up assertions. The filtered corpus passes 62 cases / 31 scripts
at infinity, with 97,646 interpreter entries and zero compilations. The seven
requested Test262 directories select 2,572 files / 4,885 variants. Batched
unoptimized infinity passes 4,882; the same three failures occur with tiering
off (the module await-using dynamic-compilation case and both try completion
value variants). A separate-process batch-size-one compatibility run reports
the same counts. It does not prove tier coverage: test262 compile explicitly
calls set_out_of_process, disabling forced tiering. The checkpoint matrix
therefore uses the existing batched in-process unit path. The runner/adapter
are unchanged.

Retention audit: a caught exception now clears temporary registers above its
handler record, resets the argument scratch and releases its temporary saved
Scope. This prevents an abandoned expression or a past loop iteration from
retaining builders, arguments or lexical Scopes until function exit. The
handler record itself remains until EndHandler reads and clears it. Finalizer
emission restores the finalizer's lexical branch context so loops inside the
protected body cannot capture its break/continue. Emission falls back above
8 MiB of bytecode per function to bound duplicated-finalizer expansion.

A post-implementation manual differential found a catch-var hole absent from
the first fixtures: `catch (e) { var e = value; }` must initialize the catch
binding. That case now resolves the current binding; ordinary var initializers
keep their direct function write. Pattern var bindings and finalizer catch
contexts have explicit regression cases too. Bytecode cache policy is v14.
The first tiered matrix attempt at `e38481b6` was stopped before completion to
include this correction. Off and zero matrix receipts remain valid for their
unchanged executable; final tiered matrices use the corrected executable.

The final cost audit also gives named object-pattern fields without rest the
existing named-property site path. This avoids materializing a static string
wrapper and repeating ToPropertyKey on each destructure. Computed keys and rest
exclusions retain the general path and observable key conversion order.

The final cross-tier audit also caught a parameter metadata error: a native
child created during default initialization was told its captured parameter
slots did not need TDZ checks. Fixed owner metadata now retains the checks for
non-simple parameter lists. A dedicated fixture exercises native and
interpreted default-created children before a later parameter initializes,
at every boundary. Cache policy is v15. The preliminary v14 tiered matrix is
not a final passing gate; its native off/zero reports are retained separately.
