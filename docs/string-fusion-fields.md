# Short strings with delimited fields

For a known string binding `head`, a join such as
`head + ":" + name + " => " + value + ";"` would first join five operands,
then append the last character in a second call. The compiler can pass
two ASCII delimiters in one immediate instead. The middle literal can
have any width. Other expressions still use the existing join helpers.
In particular, an arbitrary argument in place of `head` is a poor
predictor of reusable storage and keeps the usual grouping.

The helper checks the prefix's ownership, width and available space
once. It reserves both delimiter positions, then appends the remaining
pieces with the existing narrow-string copier. A successful join transfers
ownership to one new header, leaving earlier prefixes readable with their
original lengths. No intermediate header or list of pieces is needed.
A failed append may have touched spare bytes, but it has changed no
visible characters or ownership flags. The existing helpers handle
coercions, ropes, wider strings and insufficient capacity. The compiler
keeps conversion of the second value before evaluation of the third.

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
length check still run at the assignment. The split branch reconstructs
the original value when read. Reassignment, repeated reads, loop uses
and opaque accesses prevent the rewrite. The passes share the existing
budget of four candidate temporaries per function.

When a short static prefix initialized this accumulator, the compiler
can reserve 64 bytes at the start. A previously eight-byte buffer may
keep up to 56 extra bytes live. The maximum capacity for this producer
remains 64 bytes. No new roots or caches are introduced.

## Measurement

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
