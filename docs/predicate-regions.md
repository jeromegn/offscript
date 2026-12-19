# Sharing checks across JavaScript predicates

A string-only `switch` tests its discriminant once and groups labels by
UTF-16 length. Within a group, exact comparisons run in source order. A
match selects the original case index, preserving duplicate labels, a
middle default and fallthrough. A non-string skips directly to default or
the end. This applies to optimized, non-suspending switches with 4–128
cases. Mixed labels keep the ordinary ordered evaluation path.

In a whole module, the compiler can keep a local initialized by `typeof`
as the runtime's integer kind when its only uses are two or more comparisons
with known type names. The defining statement must dominate all reads, and
the compiler rejects any other assignment or unknown use. Reassigning the
source value leaves the saved kind unchanged. The pass considers at most
four candidates per function and skips runtimes with a prepended custom
`typeof` hook.

A strict branch comparing a local receiver's `.length` with a pooled integer
can compare the field directly for arrays and primitive strings. Other
receivers execute the original lookup and comparison at the same site.
A getter or proxy trap runs once for each comparison actually reached.
The compiler expands at most 48 such sites per module.

The focused regression is `tests/js/predicate-regions.js`. An isolated
12-product renderer experiment measured 1,119,540 user instructions per
render before these three changes and 1,084,950 after them. The successive
reductions were about 15,600 for switches, 11,600 for type comparisons and
7,300 for length checks. Wasm shrank by 86 bytes and GC traffic stayed at
74,344 bytes per render. These are medians of three warmed 4,000-minus-1,000
render pairs on CPU 4 using the same engine and concurrent string and
regular expression changes. The experiment measures the renderer alone.
