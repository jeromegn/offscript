# Bounded UTF-8 output for flat strings

After the input has been converted to a primitive string, an encoder with
a sufficiently large GC byte array can write the entire string without
checking capacity after every unit. A Latin-1 unit needs at most two bytes,
a UTF-16 unit at most three. A surrogate pair fits in four bytes. Unpaired
surrogates emit the replacement character. The flat writer takes the input
slice offset and the destination byte offset separately.

`TextEncoder.encodeInto` uses this writer only when the destination can
hold that upper bound. An exact result that happens to fit in a smaller
view still uses the general loop, which stops before a partial character.
Linear, detached, externally backed and shared storage retain their existing
bounds and copying rules.

`TextEncoder.encode` already used private upper-bound storage. It now shares
a temporary byte array with HTTP output. The array grows on demand through
768, 3,072 and 12,288 bytes. Larger requests allocate an independent
temporary as before. No guest code runs between borrowing the array and
copying the live bytes to the final buffer. The temporary never escapes.
Every JavaScript result has its own backing and the exact byte length.

HTTP uses the same one-pass staging strategy for flat strings of 48 through
4,096 UTF-16 units when the ASCII bit is clear. Shorter and longer inputs
keep the count-first path. Known ASCII strings go straight to a bulk copy.
The count-first path reads four Latin-1 units at a time and counts the
high bits to determine the number of extra UTF-8 bytes. The final zero to
three units are counted separately. The rope walker handles a surrogate
pair spanning two leaves and flattens on uncertain boundaries.

## Measurements

Nine alternating warmed pairs compared user-mode instruction counts on one
pinned core. The JavaScript exercise rotates four input lengths. The values
below use the difference between two iteration counts, with compilation
excluded and identical result checksums.

| Input and operation | Before | After | Change |
| --- | ---: | ---: | ---: |
| 24 wide units, encode | 3,382 | 2,772 | −18.0% |
| 1,024 mixed Latin-1 units, encode | 74,450 | 47,228 | −36.6% |
| 2,048 wide units, encode | 150,338 | 106,963 | −28.9% |
| 1,024 surrogate pairs, encode | 104,053 | 81,976 | −21.2% |
| 6,000 wide units, encode | 437,815 | 305,782 | −30.2% |
| 2,048 ASCII units, encode | 2,722 | 2,727 | +0.2% |
| 1,024 mixed Latin-1 units, encodeInto | 72,799 | 45,990 | −36.8% |
| 2,048 wide units, encodeInto | 148,672 | 103,708 | −30.2% |
| 2,048 mixed units, partial encodeInto | 67,932 | 68,464 | +0.8% |

The mixed Latin-1 exercise went from 3,536 to 1,484 GC bytes per encode.
The wide exercise went from 12,508 to 6,350 GC bytes. The 6,000-unit example
exceeds the scratch cap and retained its 36,220 bytes of allocation traffic.
The warmed CLI peak RSS medians rose by 448–676 KiB. Both builds included
concurrent compiler work, so that whole-process difference cannot be
attributed to the temporary alone. The linked runtime grew about 1 KiB of
Wasm and 12 KiB of native code across these builds.

For HTTP, seven alternating warmed pairs used one compiled application and
varied only the branch that selects staging. A Wasm loop called
`fs_http_dispatch` on a complete request frame, checking the response status
and body length. This measures dispatch and encoding inside the runtime.
It excludes network and guest scheduling costs.

| Response body | Instructions before | After | Change | Cycles before | After |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2,048 wide units | 188,262 | 133,337 | −29.2% | 38,709 | 28,726 |
| 4,096 Latin-1 units | 218,251 | 169,564 | −22.3% | 48,140 | 38,731 |
| HTML with accented letters and emoji | 112,176 | 86,131 | −23.2% | 25,671 | 22,408 |

The ASCII control changed by eight instructions per dispatch (under 0.1%).
Its cycle difference was +7.1% for seven pairs and +1.0% on a 15-pair
repeat. Large mixed strings still use two passes. A 26,000-unit string
alternating ASCII and Latin-1 showed why counting groups matters. With a
scalar sizing loop, a code layout change raised cycles by 18% at an
unchanged instruction count. A separate four-pair comparison including
the grouped sizing loop went from 1,292,755 to 980,796 instructions and
247,071 to 174,484 cycles. Dispatch allocation traffic was unchanged.
