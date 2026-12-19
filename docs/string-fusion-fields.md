# Short strings with delimited fields

For a known string binding `head`, a join such as
`head + ":" + name + " => " + value + ";"` would first join five operands,
then append the last character in a second call. The compiler can pass
two ASCII delimiters in one immediate instead. The middle literal can
have any width. Other expressions still use the existing join helpers.
In particular, an arbitrary argument in place of `head` is a poor
predictor of reusable storage and keeps the usual grouping.

The helper checks the prefix's ownership, width and available space
once. It reserves both delimiter positions and writes the remaining
pieces into unpublished bytes. Short literals are classified while
copying up to eight UTF-16 units. A wide unit rejects the tentative
copy. Until every piece fits, neither visible characters nor ownership
flags change. Coercions and unsupported layouts keep the general path.

A successful flat join transfers ownership to one new header. Earlier
prefixes retain their original lengths. When the first field is an
ASCII rope or a large flat ASCII string, the helper can instead put
the prefix and suffix next to each other in the same small backing
array. Two immutable slices surround the field in the result rope.
For example, `head + "[" + body + "::" + key + "]"` stores the visible
pieces `head + "["` and `"::" + key + "]"` consecutively. Neither slice
owns the spare bytes. The helper checks the combined length before
publishing the slices and leaves room for both nodes within the rope
depth limit of 1,024. Backings of 128 bytes or more stay on the general
path.

## Binary joins

When both operands have already passed string conversion, an empty
operand can return the other heap string directly. A literal result
uses the existing decoded-literal cache to preserve the addition
helper's concrete string result. Two large ASCII operands can form a
rope with the known lengths and depths. The usual coalescing path
remains available for short appends and for a fitting owned buffer.

For single-unit appends through 64 units, narrow and UTF-16 builders
use only the padding available at the next eight-byte boundary. This
can require more growth steps than reserving 32 or 64 bytes early.
The final backing fits the allocation size of an exact-length string.

## Delayed assembly

Whole-program compilation can also combine two temporaries around a
value when each temporary is consumed at most once on each path.

```js
const end = " /" + key + ".";
const start = head + "[";
if (split) return [start, text, end];
return start + text + end;
```

After the existing suffix pass, the leading temporary can hold the
converted primitive instead of a concatenated string. Conversion and the
length check still run at the assignment, together in a single helper.
A string guard can remove a second conversion only when the same local
is read immediately in the guarded arm. The split branch reconstructs
the original value when read. Reassignment, repeated reads, loop uses
and opaque accesses prevent the rewrite. The passes share the existing
budget of four candidate temporaries per function.

When a short static prefix initialized this accumulator, the compiler
can reserve 64 bytes at the start for a literal or flat ASCII operand.
A previously eight-byte buffer may
keep up to 56 extra bytes live. The maximum capacity for this producer
remains 64 bytes. No new roots or caches are introduced.

## Initial measurements

The isolated 12-product SSR comparison used the same reference engine,
warm caches and CPU 5. A text round trip of the reference module served
as the control. The candidate replaced only the affected runtime helpers
and matching join sequences with the compiler's emitted operations.
The table reports medians of six alternating 4,000-minus-1,000 render
pairs divided by 3,000.

| Per render | Control | Fused fields |
| --- | ---: | ---: |
| User instructions | 1,225,305 | 1,141,964 |
| User cycles | 389,695 | 361,638 |
| Run time | 74.10 µs | 68.77 µs |
| GC allocation traffic | 81,248 B | 74,344 B |

The isolated 1,000-render Wasm module grew by 456 bytes. GC allocation
traffic measures churn. It does not establish a change in resident memory.

The compiler does not match every equivalent source expression. In a
separate small record formatter that used only the direct six-piece
join, instructions rose by 1.2% and allocation by 4 bytes per record.
A parameter-led formatter kept its original allocation count and
instruction count within 0.1%. Those checks compared complete compiler
builds, with the same reference engine and matching output.

The regression in `tests/js/string-fusion-fields.js` exercises aliases,
split results, size boundaries, wide characters, UTF-8 encoding,
reentrant conversions and exceptions. The compiler test in
`src/string_fusion.rs` checks the actual fused operation and conversion
order.
