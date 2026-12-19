# Bounded flat string joins

An expression such as the following produces eleven pieces. A chain of
binary joins can allocate a rope node and a string header at each step,
even when the entire result fits in a short byte array.

```js
function article(row) {
  return `<article class="${row.c}"><span id="${row.id}">${row.name}</span><b title="posted">${row.stamp}</b><div data-kind="${row.tag}"></div></article>`;
}
```

## Storage and evaluation order

Template interpolation converts operands in source order. Once those
conversions are complete, the runtime measures the total and checks the
string length limit. For a template, `String.raw` or `String.prototype.concat`,
the runtime can copy all the pieces into one exact buffer when the result
is shorter than 64 UTF-16 units. At 64 through 512 units, it does so if
there are at least four nonempty pieces averaging at most 32 units each.
The bound limits copying when a long value appears inside a small wrapper.
Longer and sparser joins keep rope sharing.

The narrow copy loop uses the existing checked literal copy and Wasm
`array.copy` for byte views at their original offsets. The ordinary writer
handles rope sources and wide output. The fast path holds no references
past the join and requires no cache.

With a nonempty receiver, `concat` can borrow its call arguments for a
list of nonempty primitive strings. At an empty value, overflow or another
type, it saves the already measured prefix and resumes the ordinary loop
at that argument. User conversions still happen once, including throws.
`String.raw` retains its existing ordered property reads and conversions.

Three-to-five-operand addition chains can also use one flat result for
64 through 127 units when at least 16 units follow the first operand.
That last condition preserves tail coalescing for repeated tiny appends
to an established prefix. Only short results get spare capacity on a
fresh allocation. The owner check still runs after operand conversions.

## Measurements

These figures are from three alternating, warmed pairs on CPU 3 with
whole linking. The table reports the median difference between fixed
iteration counts divided by the extra rows. GC bytes are occupied plus
reclaimed bytes. Compilation and instantiation costs cancel in the
difference. For the standalone rows, the driver rendered 256 records per
batch, ran 93 and 465 batches, and consumed the length and an indexed
character of each result. The four standalone cases use the same markup.

| Workload | Instructions before | Instructions after | GC bytes before | GC bytes after |
| --- | ---: | ---: | ---: | ---: |
| Article template | 8,162 | 3,175 | 832 | 232 |
| `String.prototype.concat` | 7,975 | 3,527 | 880 | 224 |
| `String.raw` | 9,962 | 6,231 | 968 | 368 |
| Addition chain | 6,687 | 4,022 | 640 | 424 |
| App templating, first section | 57,574 | 40,810 | 4,986 | 3,181 |
| App templating, all sections | 331,382 | 316,951 | 21,149 | 19,393 |

The first section of `bench/workloads/app-templating/bench.js` used the
same 600 products for three and twelve repetitions. The full workload
used one and four repetitions with unchanged checksums. Its second
section alone fell from 42,046 to 41,140 instructions per product while
allocation traffic rose from 2,861 to 2,909 bytes. A three-piece sparse
wrapper consumed for its length rose from 1,448 to 1,478 instructions
with unchanged allocation traffic. This optimization targets many small
fields and has limited effect on large shared strings.

The comparison uses an integrated build and a later build with other
compiler work in progress. Isolated Wasm edits to the original template
helper gave a similar 40,777 instructions per product in the first
section. The later whole module grew by 594 bytes for the standalone
template and 669 bytes for the full workload.

The same first section with runtime linking fell from 58,337 to 40,934
instructions per product. For twelve repetitions with whole linking,
median process peak RSS fell from 42 to 38 MiB. The standalone template
stayed at 32 MiB. With a 2 MiB heap and 50,000 mixed-width rows,
end-of-run resident GC memory went from 1.16 to 1.02 MiB for whole
linking and 1.30 to 1.16 MiB for runtime linking. Those samples include
unused space and depend on collection timing.

The focused regression covers source slices, rope inputs, coercion order,
aliases, unpaired surrogates and threshold boundaries. An HTTP fixture
also returned all 84 expected response bodies and headers with four
concurrent clients across the host, whole-linked VM and runtime-linked VM.
Response sizes ranged from 1,340 to 470,936 bytes.
