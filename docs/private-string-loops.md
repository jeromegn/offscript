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

The compiler checks a local initialized with the empty string before a
top-level block. Every use inside that block must be a self-append in a
loop. The compiler checks the stack effects of the right operand and
accounts for every reference to the discarded assignment temporary.
Reading a prefix, exposing an assignment result, reassigning the local,
or encountering unknown instructions in the expression keeps the ordinary
operations. A linked unit also needs the corresponding runtime helpers.

The first append produces an ordinary string. Once two short pieces have
accumulated, the runtime copies the first piece into a private buffer.
This preserves aliases to the original string and avoids creating a
builder for an empty loop. A two-to-five-piece join can write into spare
bytes. The length changes only when every piece succeeds. Otherwise the
original join handles conversion and exceptions. Template interpolations
retain their individual conversions and string hints.

The buffer starts at 32 or 64 code units and doubles up to 4,096. Narrow
storage can widen to UTF-16. On rollover, the runtime seals the old chunk
into an immutable rope prefix. It checks that the next full chunk fits
under the string length limit. A growth requiring more than 32 new units
takes the general concatenation path. Leaving the block publishes an
ordinary string and trims a tail with more than 32 spare units. There is
no global pool or request cache.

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
