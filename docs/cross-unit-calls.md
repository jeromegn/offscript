# Calls between promoted units

Two independent experiments target calls left after specialization. Both
default to off. Each combination has its own compiled cache entries.

## Join a method read and a call

With `OFFSCRIPT_METHOD_PAIR=1`, promoted code can use one helper for
`object.method(args)`. Sites of the same arity in a unit share the helper.
It checks the live property cache, including the shape, prototype holder
and mutation epoch, then reads the current slot. On a miss it performs
the ordinary read once. Both paths call the value they just read with the
original receiver.

This works for up to four arguments whose evaluation can safely move before
the read. A getter must still run before any observable argument effect.
The compiler also rules out local writes that an exception handler or later
code might see. Loop sites that already use a local method reader keep it.

## Enter a closure across a unit boundary

With `OFFSCRIPT_CROSS_CALL=1`, the caller can check the live closure and
call through its code table directly. This saves a trip through the shared
`fs_call_scalarN` or `fs_call_wide8` entry. The closure supplies its code
index, scope and lexical receiver. The caller retains no target. A different
realm, incompatible strictness, an unmarked function or a non-callable
value takes the original path with the same operands.

The compiler first uses call feedback for targets in other units. It can
then expand up to 12 remaining sites per function and 96 per promoted unit,
with loops first. When both experiments are active, shared method helpers
take priority over this expansion. Constructors, tail calls, special numeric
returns and Map and Set intrinsics keep their existing paths.

## Check coverage

`OFFSCRIPT_TIER_STATS=1` reports compiled sites in `offscript-method-pairs`,
`offscript-direct-calls` (the `cross_unit` field) and `offscript-cross-calls`.
A compiled site might never run. Add `OFFSCRIPT_GUARD_STATS=1` to count
executions during adaptive training. `offscript-guard-counts` reports method
calls by arity, own and inherited slot hits, general call fallbacks, and
hits and misses for observed and residual calls. Only units reaching code
replacement report counters. Disable counters when timing requests.
