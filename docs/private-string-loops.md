# Private string append loops

A serializer often builds one string with repeated appends. Each row may
also create short intermediate strings. This loop can write directly into
one growable buffer, including the separators.

```js
function format(rows) {
  let result = "";
  for (let i = 0; i < rows.length; i++) {
    const row = rows[i];
    const method = row.method, path = row.path, code = row.code;
    const elapsed = row.elapsed, user = row.user;
    if (user !== "") result += user + " ";
    result += method + " " + path + " ";
    result += code + " " + elapsed + "ms\n";
  }
  return result;
}
```

## Eligibility and behavior

The compiler checks a local initialized with a pooled string literal of
up to 32 code units before a loop region. Every use inside that
block must be a self-append in a loop. The compiler checks the stack
effects of the right operand and accounts for every reference to the
discarded assignment temporary.
Reading a prefix, exposing an assignment result, reassigning the local,
or encountering unknown instructions in the expression keeps the ordinary
operations. A linked unit also needs the corresponding runtime helpers.

In a nested block, all accesses to the local must occur in that same
instruction list starting at its initializer, including child statements.
This covers a row built afresh by an inner loop on every outer iteration.
A labeled break, continue or throw can skip the final conversion. An outer
read, a read in a surrounding exception handler or a read before the next
initializer rules out the optimization, so such exits cannot expose an
unfinished buffer. The function-wide search budget remains four candidate
initializers.

With an empty seed the first append produces an ordinary string.
Once two short pieces have accumulated, the runtime copies the first
piece into a private buffer.
This preserves aliases to the original string and avoids creating a
builder for an empty loop. A two-to-five-piece join can write into spare
bytes. The length changes only when every piece succeeds. Otherwise the
original join handles conversion and exceptions. Template interpolations
retain their individual conversions and string hints.

For ordinary appends the buffer starts at 32 or 64 code units and doubles
up to 4,096. Narrow storage can widen to UTF-16. On rollover, the runtime
seals the old chunk into an immutable rope prefix. It checks that the
next full chunk fits
under the string length limit. A growth requiring more than 32 new units
takes the general concatenation path. Leaving the block publishes an
ordinary string and trims a tail with more than 32 spare units. There is
no global pool or request cache.

## Minified loops and larger templates

A `var` initializer in a `for` statement runs even if there are zero
iterations. When that statement appears directly in a list of statements,
the string proof can include the rest of the same list. Earlier reads,
hoisted function declarations that read the variable, redeclarations,
and initializers that execution could skip still prevent the proof.

```js
function labels(rows) {
  for (var out = "", i = 0; i < rows.length; ++i) out += rows[i].name;
  return out;
}
```

The compiler also recognizes `out = out + id + "=" + name + ";"` when
the complete sum fits one join. The initial `out` supplies the buffer.
Conditional separators and property reads still execute in place.

Templates with 6 to 32 parts keep the array of converted values. For
a narrow prefix of up to 128 units, the runtime can copy the prefix into
an independent 128-unit buffer and write the row there. If all pieces
fit, it commits the length and ASCII flag together. Otherwise it builds
the original row. A narrow row of up to 128 units can grow the buffer
when the row would fit in an empty buffer of the same capacity. Wider
or larger rows that need growth take ordinary concatenation. This keeps
the 4,096-unit chunk limit and the 32-unit cap on unused published space.

## Measurements

The log formatter above used string fields with a user on three quarters
of rows. The consumer read length and a character at a varying offset.
The table shows user-mode instructions and allocated GC bytes per row.
For the control, the same generated whole-module Wasm was reassembled
with ordinary joins in this loop. Both sides ran on the same runtime.
Each value is the median of five warmed pairs on one isolated CPU, with
the smaller batch subtracted from the larger. Batches contained
`max(5, floor(64000 / rows.length))` and five times that many calls.

| Rows | Output units | Instructions before | Instructions after | GC bytes before | GC bytes after |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 12 | 320 | 3,783 | 2,336 | 507 | 184 |
| 256 | 7,056 | 3,507 | 1,639 | 519 | 94 |
| 4,096 | 113,050 | 3,660 | 1,596 | 534 | 59 |
| 16,384 | 452,197 | 4,733 | 1,598 | 617 | 58 |

A separate build comparison for the linked runtime at 256 rows measured
3,612 to 1,607 instructions per row. Using template literals in the same
formatter measured 3,857 to 1,659. The linked script grew by 71 bytes
and stripped whole-module Wasm grew by 1,457 bytes for the ordinary
formatter. The Catalog SSR application had no qualifying loops.

The setup cost is visible for very short loops. Appending the same three
characters twice increased instructions by 0.7% and allocated an extra
48 bytes per call. At eight appends the same loop used 9.3% fewer
instructions and saved 192 bytes per call.

For 4,096 rows the warmed linked process peaked at 37 MiB, down from
45 MiB. At 16,384 rows the whole-module process peaked at 41 MiB on both
sides, with about 304 KiB more resident GC memory in the candidate.
In a separate pressure check alternating narrow and wide 50,000-unit
outputs, increasing repetitions from 64 to 512 left post-collection
occupancy unchanged in each mode. Both stayed in the initial 2 MiB heap.
A 4.5-million-unit output also crossed the depth limit for ropes and
required a larger heap. Consumers that require flat strings still pay
for flattening.

### Expanded loop coverage

These linked-runtime comparisons used separate builds on a shared host
and one isolated CPU. Each number is the median of three warmed pairs.
The low batch had `max(5, floor(32000 / rows.length))` calls and the high
batch had five times as many. Rows had short string fields for class,
identifier, name, timestamp and tag. The consumer read the length and a
character at a varying offset.

| Work per row | Rows | Instructions before | Instructions after | GC bytes before | GC bytes after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Minified `var` loop appending a name | 256 | 851 | 346 | 97 | 23 |
| Self-assignment of a key and value | 256 | 1,445 | 830 | 116 | 50 |
| Name with a conditional comma | 256 | 1,218 | 570 | 155 | 26 |
| Seven-part list item template | 256 | 2,577 | 1,587 | 230 | 160 |
| Eleven-part article template | 256 | 7,872 | 2,993 | 866 | 449 |
| Eleven-part article template | 4,096 | 9,205 | 3,048 | 1,154 | 439 |

The two-row list increased GC allocation by 44 bytes per row. At 12 rows
it saved 26 bytes per row. With wide text or 224-byte names the list
used the same GC bytes and up to 1.5% more instructions. Stripped Wasm
for the whole-module article example grew 443 bytes. With the same
runtime and only the template transformation reversed in generated Wasm,
the 256-row article measured 7,626 to 2,773 instructions per row.

Resident GC memory for the linked 4,096-row article fell from 13.6 to
12.6 MB.
The process peak rose from 45 to 49 MiB across builds that included
other compiler changes. With just the template transformation toggled
on the same runtime, the whole-module process peaked at 42 MiB on both
sides. In a separate pressure check, 64 and 512 calls
producing 47,360-unit Latin-1 outputs had equal post-collection occupancy
in each mode under a 2 MiB heap. A 4,514,000-unit output crossed the rope
depth limit and grew the heap.


## Nested-loop measurements

The inner list-item loop of `bench/gc/strings.js` starts from an empty
string in each outer iteration, then splits the result and joins the
parts. Median per-item work in three alternating, warmed CPU 3 pairs
used the 250-minus-50 outer iteration difference, with 500 items in
each iteration.

| Link mode | Instructions before | Instructions after | GC bytes before | GC bytes after |
| --- | ---: | ---: | ---: | ---: |
| Whole | 4,077 | 3,126 | 330 | 197 |
| Runtime | 4,149 | 3,159 | 330 | 197 |

The whole module grew by 7,244 bytes as the private append helpers
became reachable. Peak RSS stayed at 32 MiB. End-of-run resident GC
memory fell from 4.56 to 4.41 MiB. These are integrated source builds.
An isolated Wasm rewrite of the same loop also yielded 3,126
instructions per item.

For a 256-row nested serializer using a five-part list-item template,
the same change reduced whole-linked instructions from 1,919 to 1,011
per row. An example reading previous prefixes remained on the original
path at about 470 GC bytes per row.
