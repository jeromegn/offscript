# Guarded calls in separately linked JavaScript modules

## Method aliases

The compiler can recognize a local call to a built-in method saved in a
top-level variable. For example, a recursive formatter might use an alias
of `Array.isArray` to decide whether to visit children.

```js
const isList = Array.isArray
function visit(value) {
  return isList(value) ? value.map(visit) : String(value)
}
```

Whole-program compilation already passed known aliases to the call
protocol. A separately linked module now uses its checked syntax to
identify the original call positions before wrapping the module. The
declarator must bind an existing supported static method such as
`Array.isArray`, `Math.floor` or `Object.create`. A write, redeclaration,
shadowing binding or direct eval excludes the hint.

The same intrinsic used by ordinary method calls checks the callee's
identity at run time. The callee and arguments are evaluated in source
order. A method replaced before the alias initializer therefore receives
the same argument values and receiver. Proxies, including revoked ones,
and `Array.prototype` retain the generic behavior for `Array.isArray`.
The compiler discards position hints after emission.

## Wide calls

The [wide frontend](wide-eight-slot-calls.md) accepts eight argument
slots after the callee and receiver, with an argument count and metadata
at the end. When the function lives in a separately compiled runtime
the unit may know the call's name without having a local declaration
for stack-effect analysis. Using the frontend's fixed arity lets the
compiler find all twelve operands and apply the existing guarded direct
call when the target is known.

Only operands safe to put in either arm are eligible. A local function
reference is checked against the unit's relocated code index and call
protocol. Replacing the binding, changing the realm or failing the call
context check preserves the generic fallback. The direct arm uses the
actual function's closure scope and delegates call-depth accounting to
the existing body.

A null receiver selects the stored receiver of the function, matching
the wide frontend. Linked calls retain their identity guards with live
Tier 2 enabled. Instrumentation runs after this transformation. Direct
calls to tiering candidates are routed through the appropriate table
so an installed replacement stays visible. Alias calls keep the same
callee checks before using an intrinsic.

## Measurement

A linked 12-product renderer made 303 calls to the scalar body of
`Array.isArray` and 328 calls to the eight-slot frontend per render.
The compiler's stack-effect lookup returned zero operands at all 24
candidate wide call sites in the modules with known targets.

A diagnostic build enabled and disabled the two changes independently.
At 12 products, separate seven-pair comparisons saved about 29,200
instructions for alias specialization and 23,200 for direct wide calls.
The table shows both enabled together against both disabled, using the
median of nine alternating warmed pairs on CPU 4. Each sample subtracts
a 1,000-render run from a 4,000-render run after initialization.

| Products | Instructions before | Instructions after | Cycles before | Cycles after | GC bytes in both |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 436,710 | 417,335 | 122,680 | 116,563 | 27,801 |
| 12 | 1,167,823 | 1,114,982 | 327,288 | 312,614 | 74,403 |
| 96 | 8,919,957 | 8,515,745 | 2,513,699 | 2,403,976 | 563,576 |

Instruction counts fell by 4.4–4.5%. Cycle counts varied more with
concurrent host work. Seven warm pairs of 4,000 renders at 12 products
had the same 71 minor collections and 5,738,496 resident GC bytes.
Median peak process RSS was 45 MiB before and 44 MiB after.

The three application units grew by a total of 2,884 bytes, from
418,154 to 421,038 bytes. The largest relative increase was 1.15%
in the renderer. The entry unit stayed at 35,079 bytes. Of the growth,
1,610 bytes were in code sections. Expanding more property guards
increased the entry unit by 3.75% for under 1% instruction savings.
Inlining the remaining wide-call guards added another 1,825 bytes for
less than 0.4%. Both experiments were omitted.

The `whole-program-calls` fixture covers a built-in replaced before
an alias initializer, argument order, strict receiver handling and wide
recursion followed by rebinding. Its existing cases cover shadowing,
mutable aliases, proxies and a revoked proxy.

## Live tiering

A linked VM serving the 12-product page dropped from 1,152,331 to
1,030,304 user instructions per request when the compiler kept its
guarded wide calls, alias intrinsics and [compact copy guards](linked-object-copies.md)
during live compilation. Both runs installed a specialization using
eight property sites, including seven negative reads. Removing all
instrumentation as a diagnostic brought the latter count to 1,016,651.

These counts are medians of three warmed intervals with one worker
pinned to CPU 7 and 16 concurrent requests. They compare switches in
the same diagnostic binary. Both servers returned the expected response
bodies and headers for all six reference routes. The released path keeps
live instrumentation and the original fallbacks.
