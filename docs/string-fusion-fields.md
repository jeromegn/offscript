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

The compiler can combine two temporaries around a value when each
temporary is consumed at most once on each path.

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

In a promoted function, the interpreter may already have installed the
delimiter in the store. When the unit has no local bytes for that literal,
the compiler looks up its offset in the store's sorted name table. Packing
requires exactly one ASCII code unit and a canonical lookup that returns
the same offset. This lookup records the bytes and address for validation
on cache reuse. Private relocatable literals use the unit's own bytes.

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

## Shared backing and direct rope joins

Against `0372c55ae`, counters on a 12-product render showed 201 field
joins. Forty initially fell back to multiple helpers. Sharing the two
ends of a rope and reserving room for flat prefixes reduced retries to
three. Calls to the general binary join fell from 216 to 35.

The isolated comparison used one reference engine and matched Wasm
text round trips. Only the generated string helpers and corresponding
join instructions changed. CPU 3 ran six alternating pairs after module
initialization with warm native caches. Each sample subtracts the count
for 1,000 renders from the count for 4,000 and divides by 3,000.

| Median per render | Before | After |
| --- | ---: | ---: |
| User instructions | 1,083,788 | 968,904 |
| User cycles | 306,370 | 260,524 |
| Run time | 59.90 µs | 51.22 µs |
| GC allocation traffic | 74,344 B | 72,880 B |

Independent runs at 4 and 96 products used five alternating pairs.
Instructions fell by 9.9% and 10.9% respectively. The larger input used
125 and 500 renders per pair. A small record formatter with only a
direct field join used about 0.5% more instructions and allocated four
extra bytes per record.

The 12-product Wasm grew by 1,616 bytes and its native cache by 8,440
bytes. The minimal Wasm grew by 624 bytes. Sampled resident memory for
the warmed 4,000-render processes was about 42 MiB in both builds.
A separate generation of the same source showed about 7 MiB more
resident file-backed pages in the candidate, primarily in the native
code mapping. Median anonymous RSS differed by 52 KiB in that run.
Allocation savings alone do not establish lower resident memory.

`tests/js/string-join-shared-ends.js` exercises aliases, slices, deep
nesting, reentrant conversion, and failed short literal copies. The
single-unit builder check verifies that the live backing fits an
exact-length allocation through 64 units. The 64-unit run allocated
73 objects with string optimization disabled and 71 with it enabled.

## String operands read from module bindings

Code can use a binding as a string suffix in both `x === suffix` and
`x + suffix`. For example, an empty suffix converts a value to a string
with the default primitive hint. Whole-program compilation checks the
resolved right operand after the normal module read. A read before
initialization still throws, and a read through a live binding still
observes the current value.

When the right operand is a dynamic string, strict equality can rule out
a non-string left operand without coercion. For an empty right string,
addition keeps a static left string in linear memory. Other left operands
go through the existing conversion, including object hooks and Symbol
errors. A failed type guard takes the original operation with both
evaluated operands still on the stack.

An append immediately inside a successful string test can also skip the
generic arithmetic dispatcher when the accumulator is a dynamic string.
This requires the same right-hand local, with no intervening writes or
calls. The fallback still handles a numeric or object accumulator.
The compiler applies these changes after sharing object predicate checks.
No new cache or long-lived root is needed.

The module regression in `tests/js/whole-module-sites/main.js` checks an
early read, strict equality with a wrapper, the default conversion hint,
Symbol errors, nonempty suffixes, and numeric fallback.

### Cost of the operand guards

Six alternating CPU 3 pairs used the warm renderer and the render-count
deltas above. Both modules were regenerated from the same Wasm text.
The control restored the original calls at each guarded site and kept
the same helper declarations. This isolates the guards from concurrent
compiler changes.

| Products | Instructions before | Instructions after | Instruction change | Cycle change |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 286,815 | 276,638 | −3.55% | −3.61% |
| 12 | 766,122 | 737,636 | −3.72% | −3.32% |
| 96 | 5,828,991 | 5,611,661 | −3.73% | −2.02% |

Allocation traffic was unchanged at all three sizes, including 71,984 B
per 12-product render. In three separate runs of 4,000 renders the median
sampled peak RSS was 47,636 KiB before and 47,568 KiB after. Anonymous
mappings were 11,448 and 11,500 KiB. Removing the unused helpers from
the control for a separate size check put the cost of the guards and
helpers at 273 bytes of Wasm with custom sections stripped.

A small loop comparing a value to a module binding and then adding that
binding used 7.1% fewer instructions with an empty suffix, 2.5% fewer
with a single character, and 0.8% more with a numeric binding. The guard
adds a type check on a non-string.

Two experiments were rejected. Delaying string headers behind a private
buffer saved 6,336 allocation bytes per render in an earlier build, but
only 1.2% of instructions and required additional alias tracking. A
32-entry cache for repeated literal suffixes saved 0.2% of instructions
while retaining backing arrays.

## String joins in separately compiled units

A linked program keeps its literals as immutable `$StaticString` globals.
Tier 0 and relocatable code depend on that representation. When the
literal pool already has the bytes of a one-unit ASCII delimiter, it
records the byte at the compile-time offset. Only selected pool entries
can enter this table, bounded by the 512-entry per-unit pool. The table
dies with compilation. Late cleanup can then pack the two delimiters as
immediates while leaving the globals and their relocations intact. It
requires the join helpers to be present in the linked runtime. Unknown
offsets, longer literals and non-ASCII delimiters cannot supply a packed
byte.

The same pass handles an initial unit, an eval or module unit, and a
promoted function batch. It preserves the evaluation order of conversions
and rebuilds a delayed string on paths that return the intermediate
value. The linked fixture creates closures in five separate dynamic units
and calls them again after every unit has loaded. The cases include a
zero code unit, wider delimiters and a surrogate pair.

A development switch isolated this pass on the same compiler. Five
alternating pairs on CPU 7 used the 16,000 minus 2,000 render delta for
the linked 12-product page, with the module graph already evaluated.

| Per render | No linked fusion | Linked fusion |
| --- | ---: | ---: |
| User instructions | 1,614,676 | 1,410,549 |
| User cycles | 454,085 | 378,822 |
| GC allocation bytes | 88,843 | 75,299 |

In a separate one-worker split VM run with 16 concurrent requests,
instructions per request fell from 1,777,430 to 1,580,409. The host was
busy during this experiment, so only the isolated work counts are used
for attribution. The switch was removed. Both link modes produced
byte-identical pages at 4, 12 and 96 products and with an escaped title.

## Single-use lexical bindings

A separately saved prefix and suffix can use the same join when declared
with `const` or `let`. The compiler requires an ordinary local with one
dominating initialization, no conflicting accesses and at most one read
on each path. It leaves reassigned temporaries and reads before
initialization alone. Conversions, including throws from user code, still
happen in source order. An arm that returns the components independently
reconstructs the corresponding strings.

Eleven pairs of warmed whole-program runs on a pinned core measured the
following medians per level. Each level wrapped a string in a prefix and
suffix built from an alternating short key. For the encoding rows, a
single `TextEncoder.encodeInto` after the last level wrote into an existing
buffer. Each sample subtracts a shorter run to remove fixed costs.

| Input and operation | Instructions before | After | Cycles before | After | GC bytes before | After |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 32 units, one level | 2,052 | 1,014 | 413 | 210 | 256 | 144 |
| 512 units, 24 levels | 2,111 | 1,056 | 433 | 227 | 256 | 288 |
| 512 units, 24 levels and encoding | 2,606 | 1,551 | 540 | 326 | 259 | 291 |
| 4,096 units, 96 levels and encoding | 2,619 | 1,568 | 539 | 334 | 304 | 336 |

The nested inputs keep a 64-byte buffer for each pair of affixes and
allocate 32 more bytes per level. Process peak RSS ranged from 32 to
34 MiB. In this probe, runtime linking left the temporary bindings
unchanged. The catalog renderer already used the optimized form.
