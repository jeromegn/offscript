# Tier 0 first-use native exceptions

Duplicate sloppy parameters now use one Scope cell per unique binding. The
initialization table stores each binding's last parameter index in flag bits
9 and above; mapped arguments visit only those final positions. Missing final
arguments initialize to undefined and leave earlier duplicates unmapped.
Ordinary register-only functions keep their existing initialization path.
The tiered cache identity is bumped for the metadata change.

Validation: `tier_boundaries_execute_and_tier_up` passes. The filtered independent
corpus for `tier0-duplicate-parameters` at infinity passes in both optimization
modes with zero first-use compilations. The regression covers missing arguments,
argument mutation in both directions, captures, and repeated calls. No benchmark
or checkpoint gates were run; removing first-use compilation is the expected
latency/memory benefit. Metadata size is unchanged; a parameter-name set is
transient during emission and duplicate functions allocate a Scope.

BigInt literals now read normalized decimal digits from static UTF-16 data
into one Wasm I32Array and call the same `bigint_from_digits` helper as native
lowering. No guest String or host crossing is added. Literal data uses two bytes
per digit; arithmetic/conversion costs remain the existing runtime's.

Validation: filtered BigInt independent corpus passes in both optimization modes
at infinity (zero first-use compiles) and threshold 2 (heat promotions observed).
BigInt Test262 passes all 154 variants at threshold 2 and in the optimized
tiering-off selection.

Async resource scopes now use the native disposal helpers in bytecode, with
suspension in the caller's existing frame. Nullish entries, plain synchronous
entries, async-from-sync fallback, thrown calls, rejected results, and suppressed
errors follow native ordering. Both resource kinds work in for-of heads with
per-iteration bindings and cleanup before iterator closing. Synchronous scopes
keep their compact opcodes and do not acquire async bookkeeping.

The three resource independent cases pass at infinity with zero first-use
compiles and at 2 with promotions. The new whole-module regression passes.
Await-using/using Test262: 332/342 pass at threshold 2 and tiering off; the same
six module cases and four async-generator variants fail in both settings.
Optimized threshold-2 resource Test262 passes 336/342; only the same six module
cases fail. The async-generator cases improve when kept interpreted.

Async disposal adds bounded frame registers and inline bytecode per cleanup
exit. Resource records are detached as consumed, completed frames clear roots,
and there is no additional disposal Promise/await. No runtime benchmark was run.

Direct eval now carries 16-bit caller flags and one shared private-name list per
body. Parameters, spread calls, arrows, methods, constructors and field
initializers use the existing eval helper; lexical arrows carry this/new.target
in their existing cell. Parameter eval gets its own body-var environment, and
sloppy bindings named eval no longer force native compilation. Classes containing
eval are no longer blanket native islands. The catalog/preparser is unchanged.

The eval/context and direct-class independent fixtures pass at infinity with
zero first-use compiles, and at 2 with promotions. New coverage includes default
parameters, escaped parameter closures, arrow this/new.target, spread eval,
shadowed eval, constructor defaults, initializer eval, and method super eval.
Eval-code/async-function optimized Test262 passes 613/615 at 2 and 611/615
with tiering off. The two threshold-2 failures also fail with tiering off.
Eval metadata adds ten bytes per site; private names are shared per body and
interned as immutable unit data. Ordinary opcodes/calls acquire no eval work.

Static initializers now interpret debugger statements as no-ops. Eval in arrows
created by an initializer inherits its no-arguments/new.target context, stopping
at an intervening ordinary function. The initializer regression passes in both
optimization modes at infinity with zero first-use work. It combines static
blocks, BigInt fields, function-valued fields, eval and lexical field arrows.

Remaining: with object environments required by the pinned class-context
fixture, block functions in native setup contexts, and global zero assertions.
