# Predicates and numeric updates in linked scripts

A linked unit emits local copies of some runtime helpers. Their names have an
extra prefix, even though they implement the same JavaScript operations.
Recognizing the local predicates allows the scalar call optimizer to prove
primitive exits again. The call guard is unchanged, and a failed proof takes
the original entry. In a large linked caller, an available pure exit takes
priority over copying the full callee. Only the path for an exact primitive
string or Number can bypass the call.

For an ordinary optimized script, the unit can also use the runtime's
`Array.isArray` code index and stock `typeof` tags. The array guard checks
the actual callable. Replacement functions and proxy cases keep the original
call, source position and truthiness conversion. A local holding a `typeof`
result becomes an integer only if every use compares against a known literal.
A preceding chain of pure tests may skip classification work for an Object
or Array. If it compares against an immutable module binding, the cached
value must be present and of a disjoint type. A cleared unit cache, including
after GC, takes the normal lookup. No new cache holds a module value.

## Prefix updates

A prefix update of a mutable module binding can resolve the scope, read the
binding, convert the value and write the binding through three separate sites.
For `++counter` and `--counter`, the unit can use the resolution site's cached
parent depth and slot once. It revalidates the binding name and metadata,
requires a writable binding and accepts only a Number. In that case no user
code can run before the store. The expression and binding can share the
same immutable Number. The resolved scope and both split result locals are
preserved. The temporary result reference is cleared immediately.

A failed guard changes no caller locals or binding. The existing sequence
handles a cold site, an uninitialized binding, an import, a constant, a BigInt
or a value whose conversion may re-enter JavaScript or throw. The pass emits
one shared helper only in units with matches, capped at 64 sites per unit.
The module fixture `tests/js/module-number-updates.js` covers mutation,
conversion, thrown exceptions, prefix results and reads through a closure.

## Measurement

CatalogPage was run with the runtime linked separately. The observations below
are medians of six interleaved pairs on CPU 5. Both arms used the same build,
with only these changes switched on or off, and separate warm caches. Per-render
counts use the difference between 4,000 and 1,000 renders for 4 and 12 products
and between 500 and 125 for 96. Each run checked output length.

| Products | User instructions before | After | Change | User cycles before | After | Change |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 416,967 | 385,052 | −7.65% | 112,814 | 107,828 | −4.42% |
| 12 | 1,114,692 | 1,027,382 | −7.83% | 303,909 | 286,877 | −5.60% |
| 96 | 8,506,240 | 7,838,070 | −7.86% | 2,293,588 | 2,197,534 | −4.19% |

For 12 products, three cached script units grew from 318,190 to 319,616 Wasm
bytes and from 1,012,864 to 1,017,200 serialized native bytes. GC traffic
estimated from occupied plus reclaimed bytes held at 74,403 bytes per render.
After 4,000 renders the resident GC heap was 5,718,016 bytes, up 4,096.
A separate build with the probes removed and the original local truthiness
helper preserved measured 1,027,175 instructions per render. The guarded
update still allocates a Number, and calls across unit boundaries still pay
for dynamic dispatch.

## Strict arguments and guarded slice forwarding

The remaining call profiles showed about 140 full execution-context switches
per render even though the relevant callees were ordinary JavaScript. A cold
path for materializing `arguments` read the current function. For an unmapped
arguments object the runtime always overwrites that value with its realm's
throwing accessor before using it. Linked units can pass this accessor to
the same snapshot helper directly. Mapped arguments still receive the caller's
closure through the existing protocol.

A separate guard handles `slice.call(arguments, start)` after evaluating the
method and target. If the arguments object has yet to escape, both built-ins
match in the current realm, and enough call budget remains, the callee can
copy the requested range straight from its argument slots. Otherwise the
original arguments object materializes once and the original call runs.
The pass keeps the existing limits on body size and conditional escapes.

A second six-pair measurement on the same CPU toggled only these argument
changes. The 12-product reduction breaks down to 13,670 instructions for
the snapshot change alone and 19,672 for forwarding alone. The combined
results include interactions between them.

| Products | User instructions before | After | Change | User cycles before | After | Change |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 384,966 | 372,486 | −3.24% | 106,686 | 104,242 | −2.29% |
| 12 | 1,027,175 | 994,146 | −3.22% | 294,261 | 282,718 | −3.92% |
| 96 | 7,836,542 | 7,585,999 | −3.20% | 2,159,483 | 2,082,771 | −3.55% |

The 12-product script units grew by 604 Wasm bytes and 4,544 serialized
native bytes. GC traffic fell from 74,403 to 71,987 bytes per render.
The resident GC heap after 4,000 renders fell by 32,768 bytes. The linked CLI
checks included strict and sloppy arguments, the throwing accessor, a
replaced `slice.call`, mutation of an exposed object and a recursive call
with more than four arguments.
