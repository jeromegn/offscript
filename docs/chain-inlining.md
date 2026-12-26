# Inline call chains across promoted units

`OFFSCRIPT_CHAIN_OPT=1` lets promoted module code inline small functions that
were promoted in other units, through up to three calls. It is off by default.
It needs no other flag, and it also turns on late call binding
(`OFFSCRIPT_LATE_CALLS`), because callees are often installed after a caller.

## How it works

Functions are promoted in small batches, so a hot callee is usually in another
unit, where the inliner cannot see its body. With this option a unit also
compiles private copies of small functions that call feedback names. A copy is
never installed. The caller uses it only while the live callee still has the
code index published for that function, in the right realm and strictness. The
live closure supplies the scope and any lexical receiver.

Inlined code has no effects that JavaScript can see before its last check. If
a check fails, the whole copy runs from its start, so a getter, a conversion or
an exception happens once and in its ordinary frame. If the callee is another
function, the original call runs.

The inliner reads each live module binding in place. An uninitialized
binding or one that needs the runtime fails the check. In expressions such
as `x + f(y)`, the inliner evaluates pending operands into temporary locals
in order before entering the function.

## Limits

* A copy comes from a source function of at most 480 bytes and four
  parameters, with no loop, `try`, nested function, `arguments` or `eval`.
* A unit holds at most 32 copies and 6 KiB of copied source, and at most four
  plus two for each function it installs.
* The existing size budgets for callers still apply.
* A function that writes a binding or a property, or that still contains a
  call, can use a direct call to the copy.
* Only observed calls within one module qualify, in modules promoted on demand.
  Imported functions, constructors and adaptive HTTP retraining do not.
* Units with copies need their own cache entries.

Copies increase compile time and code size.

## Check coverage

Set `OFFSCRIPT_TIER_STATS=1` to inspect each compiled unit.
`offscript-chain-clones` lists the copies and counts how many are still
called. `offscript-chain-sites` counts the sites that use a copy and how
many were inlined.

Add `OFFSCRIPT_GUARD_STATS=1` to count executions. `chain_hit` counts calls
that matched, `chain_bail` those that then left the inlined code, and
`chain_miss` calls of another function. A nested chain can count a hit and then
bail in an outer call. Disable counters when timing.

To measure the inlining alone, compare against `OFFSCRIPT_LATE_CALLS=1`, with a
separate cache directory for each configuration.
