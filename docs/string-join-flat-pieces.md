# Short, flat string joins

A three-to-five-part `+` chain can contain both a literal in linear memory
and a byte view into a GC array. In particular, pooling a one-character
literal produces a byte view. Requiring two static delimiters sent even a
short expression such as `'[' + name + ']'` to the general join.

The runtime first tries to append into an owned prefix, as before. For mixed views,
`fs_string_concat_parts_flat` then checks whether every operand is an
already converted, nonempty, one-byte string and the sum fits in 63 units.
The checks use remaining room, so a long input cannot wrap the sum. Offsets
come from each view. The prefix and suffix checks retain short character
values where useful. Optional fourth and fifth operands use a small helper
that packs the length with the ASCII flag. No temporary list is allocated.

A three-piece join with two static delimiters and a dynamic string in the
middle uses a separate helper. It checks the length, representation and
width, then uses a bulk copy for a byte view longer than three units.
Keeping only the three operands in this path matters for repeated object
construction. In an isolated fixed-work Splay run, making the wider helper
handle that case raised the instruction count by 4.4%. Routing it through
the smaller helper reduced the increase to 1.2%.

A successful fresh join allocates one byte array and one result header.
Spare capacity follows the existing policy and is bounded by 64 bytes.
The input headers keep their ownership. Wide strings, ropes, empty pieces,
larger inputs and operands needing coercion continue through
`fs_string_concat_parts_slow`. No conversion runs during the initial checks.
A failed append may have written beyond the prefix's visible length. Those
bytes stay unpublished and the general path rechecks ownership after any
user code has run.

## Fusing a delayed suffix

Whole-program compilation can fold a temporary like `const end = "</" + tag + ">"`
into a later `open + body + end`. Conversion of `tag` and the length check stay at
the assignment. The local holds the converted primitive. A consumer that was
already a string join receives four or five operands. A different branch that
returns the temporary reconstructs it. Captured bindings, uses in loops, writes,
and multiple uses on the same path stay on the original path. The scan considers
up to four candidates per function and four mutually exclusive reads per
candidate. Only compiler-owned pooled delimiters qualify.

A long prefix followed by three short ASCII pieces can use one flat tail
leaf. This avoids adding two extra rope nodes for most fused closing tags.
For two-part joins the compiler can also retain a one-unit static prefix
within the existing constant budget, preserving the direct literal copy.
The delayed-suffix regression checks observable conversion order, aliases,
branch results, exceptions, wide input, unpaired surrogates and long ropes.

## Isolated measurement

The control was the 12-card renderer at Offscript `d26e44fef` with Wasmtime
`8effb9f531`. The loop ran in a Promise callback after module evaluation.
It checked the first result against the full reference markup and checked
the total length. To isolate this change from concurrent compiler edits,
both modules went through the same Wasm text round trip. Only the runtime
join helpers changed in the candidate. Both ran on the reference engine
with warm caches on CPU 6. Values are medians of three alternating pairs
of 4,000 minus 1,000 renders, divided by 3,000.

| Per render | Control | Flat joins |
| --- | ---: | ---: |
| User instructions | 1,428,226 | 1,374,122 |
| User cycles | 446,737 | 435,314 |
| Run time | 85.10 µs | 82.83 µs |
| GC allocation traffic | 88,952 B | 88,952 B |

The candidate module grew by 401 bytes in this experiment. Separate
instrumented runs counted 339 multi-part joins per render. The existing
owner path still served 60. The new path served 251, reducing general joins
from 279 to 28. Of those 28, 22 involved a rope and six used large flat
inputs. The new path avoids general checks and dispatch. The measured
string header, byte-buffer and rope counts remained 791, 401 and 111 per
render. These measurements cover the isolated runtime change. Compiler
fusion can change the actual mix of joins.

The regression in `tests/js/string-join-flat-pieces.js` checks byte views,
UTF-8 output, aliasing, size boundaries and observable or throwing
conversions. The eight focused string regressions passed in both compiler
modes.
