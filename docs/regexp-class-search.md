# Searching and replacing exact character classes

The runtime already records a capture-free ASCII character class as four
32-bit words, one bit for each ASCII unit. It uses the vacant capture-name
field on the existing RegExp record. The matcher for a single literal or
escape such as `/\d/` can use the same representation. Parsing a plain class
now uses three 64-bit scratch words. The larger 262-word temporary is needed
only for anchored alternatives.

## When the bitmap is sufficient

A four-word bitmap describes the **entire match**, which is always one
UTF-16 unit. The five-word form includes non-ASCII behavior, and longer
forms can be prefix filters for patterns with capture groups. They continue
through the existing matcher. Unicode case folding, Unicode sets, and
unsupported escape syntax also keep their existing paths.

The ordinary method checks still run first. A custom `exec`, a splitter
created by a custom species, or a `lastIndex` conversion that can invoke
guest code cannot be skipped. Stateful `test` converts the index first,
reloads the matcher after a possible `compile`, and uses the same
writability checks on both hit and miss. A sticky test examines only the
unit at the corrected start position. `exec` still builds its match array.

`search`, global `match`, and the private split loop can find the next match
by reading literal memory, one-byte string storage, or UTF-16 string storage
without first copying the subject to the matching engine. Slices use the
current backing offset after flattening. Split limits are enforced while
appending pieces. A global match miss never allocates the output array.

For replacements the builder starts at the first hit. The existing
small-callback path handles up to two short hits. Longer inputs and more
matches use a constant amount of matching state, independent of hit count.
The text is immutable, the saved class is complete, and a match consumes
exactly one unit. This lets the callback loop discover later offsets on
demand even when the callback re-enters matching, recompiles the receiver,
or overrides `exec`. The global index is reset before callbacks, and their
subsequent writes are preserved. Template substitution now receives the
whole-match bounds directly. Capture references still use the engine for
patterns with groups.

## Measurements

These are medians of nine alternating warmed pairs on one pinned core,
using linked units and identical output checksums. Instruction counts
come from the difference between two iteration counts. The HTML exercise
renders twelve items with three escaping calls each and changes one name
per iteration. It uses the difference between 500 and 2,000 renders.
The separate CatalogPage control uses 1,000 and 4,000 renders.

| Operation | Instructions before | Instructions after | Change |
| --- | ---: | ---: | ---: |
| Search short text with rare hits | 2,660 | 1,694 | −36.3% |
| Global callback on markup | 10,793 | 6,732 | −37.6% |
| Global match on markup | 6,036 | 3,301 | −45.3% |
| Split markup | 7,492 | 4,909 | −34.5% |
| Split long text with limit 2 | 23,611 | 9,303 | −60.6% |
| Stateful global test | 2,283 | 1,226 | −46.3% |
| HTML with callback escaping | 175,984 | 155,625 | −11.6% |
| CatalogPage control | 945,481 | 945,534 | +0.01% |

The callback HTML exercise took 43,032 then 35,501 cycles per render and
allocated 8,933 then 7,397 GC bytes. An explicitly constructed class plus
search dropped from 2,256 to 184 GC bytes per iteration. Split no longer
allocates a second result array, including on capture fallbacks. A global
test with captures cost about 1% more instructions. CatalogPage uses a
different escape loop and saw no material improvement here.

The linked runtime grew 1,640 bytes of Wasm and 9,040 native artifact
bytes. Median warmed peak RSS changed from 46,884 to 46,828 KiB for the
callback HTML exercise and from 50,240 to 50,344 KiB for CatalogPage.
These small RSS differences do not establish a retained memory change.
