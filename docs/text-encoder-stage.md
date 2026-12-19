# Bounded UTF-8 output for flat strings

After the input has been converted to a primitive string, an encoder with
a sufficiently large GC byte array can write the entire string without
checking capacity after every unit. A Latin-1 unit needs at most two bytes,
a UTF-16 unit at most three. A surrogate pair fits in four bytes. Unpaired
surrogates emit the replacement character. The flat writer takes the input
slice offset and the destination byte offset separately.

When the destination cannot hold that upper bound, `TextEncoder.encodeInto`
divides the available bytes by the worst-case bytes per unit. If at least
64 units fit, it writes that prefix and reuses the spare capacity for the
next one. A prefix ending in a high surrogate leaves that unit for the next
pass. When the safe prefix gets short, the checked loop stops at the last
complete scalar. That loop also takes over if the prefix expands by at most
one byte per 16 units. This keeps long bulk copies together. Linear,
detached, externally backed and shared storage retain their existing bounds
and copying rules.

For Latin-1, the flat writer inspects four bytes at a time. Four clear
high bits lead to the existing bulk ASCII copy. Otherwise the writer packs
the first two units into two to four UTF-8 bytes. If a high byte precedes
ASCII, it encodes the high byte alone so the bulk scanner can see the
entire next run. The scalar tail never reads past the slice. Large HTTP
responses and Latin-1 rope leaves reuse this writer after the size pass.
The size pass still checks for a surrogate pair spanning two leaves.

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

## Partial views and paired Latin-1 output

A subsequent comparison used the staged writer above as the baseline.
Seven alternating warmed pairs on one CPU used the same iteration delta
and verified matching checksums. Four inputs rotate, each shorter by one
repetition. Sizes below describe the longest input.

| Operation | Instructions before | After | Cycles before | After |
| --- | ---: | ---: | ---: | ---: |
| 4,096 units of `café`, 5,119-byte view | 307,102 | 92,704 | 51,240 | 14,272 |
| 2,048 alternating ASCII and Latin-1 units, 3,072-byte view | 121,057 | 54,830 | 19,229 | 8,184 |
| 2,048 mixed UTF-16 units, 2,048-byte view | 70,529 | 43,877 | 10,930 | 6,880 |
| 1,024 surrogate pairs, 4,096-byte view | 111,848 | 78,688 | 19,665 | 13,862 |
| 1,024 units of `café`, encode | 47,235 | 24,263 | 8,385 | 4,147 |
| 26,000 alternating ASCII and Latin-1 units, encode | 882,506 | 674,603 | 154,857 | 117,324 |

Short runs of the ASCII controls had unstable cycle counts. Eleven longer
pairs showed less than 0.1% instruction difference and less than 0.4%
cycle difference for both ASCII workloads.
With one wide unit after 2,048 ASCII units, partial writes changed by
+1.7% instructions and +0.4% cycles. In the reverse order, those
figures were +2.1% and +0.1%. The linear-memory control used the
existing checked loop and rose by 1.7% in instructions and 5.9% in
cycles. Sparse accented prose saved 3.5% of instructions and took 4.0%
more cycles.

One dense pattern was sensitive to the caller. In 13 additional pairs,
the direct encoder loop over repeated `éñøj` took 30,381 cycles instead
of 23,129 (+31.4%), even though instructions dropped from 140,845 to
111,242. The HTTP loop below improved on the same input. Direct encoding
of alternating ASCII and Latin-1 units used 25.5% fewer cycles. Repeated
Latin-1 high bytes used 17.5% fewer cycles. These measurements do not
establish the cause of the dense pattern's slowdown.

The linked runtime grew 416 Wasm bytes. Its native artifact
stayed at 15,539,128 bytes. Partial writes still allocate 72 GC
bytes per call. In five warmed 24,000-call runs of the `café` workload, the
GC heap stayed at 2,277,376 resident bytes. Peak sampled RSS changed from
42,668 to 36,744 KiB. File-backed pages changed from 35,328 to 29,424 KiB
and anonymous RSS from 7,340 to 7,320 KiB. The lower process peak
came almost entirely from file-backed pages.

The warmed HTTP dispatch loop described above includes the shared
Latin-1 writer. The HTTP Wasm artifact grew 190 bytes. Allocation
traffic was unchanged.

| Response body | Instructions before | After | Cycles before | After |
| --- | ---: | ---: | ---: | ---: |
| 4,096 units of `café` | 210,678 | 117,698 | 41,466 | 24,191 |
| 4,096 units of `éñøj` | 169,742 | 140,112 | 40,991 | 30,509 |
| 2,048 alternating ASCII and Latin-1 units | 97,498 | 81,158 | 20,763 | 17,709 |
| 26,000 alternating ASCII and Latin-1 units | 974,545 | 818,583 | 182,875 | 142,780 |
| 4,096 ASCII units | 28,919 | 28,907 | 9,387 | 9,560 |

Direct checks covered all 65,536 Latin-1 byte pairs and 6,000 partial
writes in each of the runtime-linked, whole-program and portable modes.
The host, portable host, split VM and whole-program VM each served 619
sequential and 1,857 concurrent requests. Every status, body byte and
custom size header matched the expected value. Inputs included repeated
high bytes and a surrogate pair split between two strings.
