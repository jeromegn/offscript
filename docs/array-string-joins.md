# Writing joined array elements

`Array.prototype.join` snapshots the length and converts the separator
before reading the elements. Dense arrays containing only primitive
strings, `null` and `undefined` can lend their backing array to the writer.
A hole has a separate sentinel and can expose an inherited property.
For holes, objects and other receivers the runtime still performs ordered
property reads and conversions into a temporary list.
An element's conversion can change a later indexed property. Both paths
check the total against the string length limit before allocating output.

The two paths share a writer. The width scan uses the ASCII flag on
dynamic strings and reads a literal directly from linear memory. The
writer stores a single byte directly, copies longer byte views from
their original offsets, and uses the general writer for rope sources
and wide results. Joining with an empty separator sets the number
of separator copies to zero. Its conversion still takes place, even
for an empty collection.

The writer skips the contents of a `null` or `undefined` field while
preserving the separators on either side. The temporary list can leave
such a field at its initial null reference. A conversion of a non-null
element that returns a primitive null still produces the text `null`.
Only after all conversions does a zero-length result reuse the empty
string when the primitive pool is enabled.

## Measurements

These are median user-mode instructions per element from three alternating,
warmed pairs pinned to CPU 3. The dense driver compared 46 and 230 joins
of 2,048 elements. The mixed driver compared 210 and 1,050 joins of
384 elements, with one number and otherwise eight-byte strings.
Each join contributed its length and an indexed character to the result.

| Input | Separator | Whole before | Whole after |
| --- | --- | ---: | ---: |
| Literal strings | Empty | 240 | 179 |
| Byte strings and views | Empty | 211 | 158 |
| One-byte strings | Empty | 155 | 91 |
| Wide strings | Empty | 193 | 154 |
| Literal strings | Vertical bar | 208 | 190 |
| Byte strings and views | Vertical bar | 179 | 169 |
| Mixed | Empty | 427 | 299 |

With runtime linking, the byte-string case fell from 214 to 162
instructions per element and the mixed case from 431 to 303.
On eight-element arrays, iteration and call overhead were more
prominent. Literal joins with an empty separator fell from 924
to 870 instructions per element. Tests with long pieces had noisier
cycle counts. For example, one 384-element input containing 512-byte
strings and a converting object fell from 616 to 490 instructions per
element while cycles rose from 260 to 276.

The byte-string case kept the same 4.25 MiB of end-of-run resident GC
memory and 32 MiB peak RSS. GC allocation traffic was unchanged.
The combined encoded bodies of the join wrapper, implementation and
helpers shrank from 1,917 to 1,593 bytes. These were integrated builds
with other changes in flight. The corresponding whole Wasm file grew
by 1,270 bytes to 1,037,439 bytes.

A separate application probe built nested list-item loops, joined
each array both before and after adding a named property, and compared
the complete results. With nested loop accumulation also enabled, 1,024
iterations on a 2 MiB heap reduced observed process peak RSS from 31
to 29 MiB with whole linking and left it at 38 MiB with runtime linking.
An HTTP probe returned all 84 expected bodies and response headers
across a host and two VM link modes, with four concurrent clients and
payloads from 350 to 404,351 bytes.

## Empty fields

A further comparison against `8aa35ea5b` used the same 2,048-element
driver. The medians below are per field, over three alternating warmed
pairs on CPU 3 with whole linking. GC bytes count occupied and reclaimed
bytes. Text fields included literals, repeated strings and wide text.
The empty separator was used except where indicated.

| Input | Instructions before | Instructions after | GC bytes before | GC bytes after |
| --- | ---: | ---: | ---: | ---: |
| One undefined per four fields | 240 | 108 | 18.1 | 6.1 |
| One null per four wide fields | 238 | 123 | 14.1 | 2.1 |
| Only null and undefined, vertical bar | 226 | 61 | 37.1 | 1.1 |
| Literal strings | 155 | 147 | 3.9 | 3.9 |
| One hole, vertical bar | 226 | 215 | 6.1 | 6.1 |

With runtime linking the first case fell from 239 to 119 instructions
per field. The all-empty fields separated by vertical bars fell from
207 to 61. With whole linking the combined encoded bodies of the join
functions grew by 37 bytes, from 1,587 to 1,624.

At 230 joins, the first case ended with 3.26 MiB of resident GC
memory, down from 4.31 MiB. Median process peak RSS stayed at 31 MiB.
In the all-empty case, resident GC memory fell from 4.45 to 1.02 MiB
and peak RSS from 32 to 29 MiB. End-of-run figures include unused
space and depend on when collection occurs.
