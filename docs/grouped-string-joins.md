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

When literal chunks alternate with substitutions in an untagged
template, the compiler counts the cooked UTF-16 units and combines
their bits while collecting the literal data. This gives the runtime
the total literal length and the narrowest representation that fits
all the literals. Only the converted substitutions need measuring at
run time. An omitted first or last literal preserves the pattern. An
empty interior literal puts two substitutions next to each other and
uses the ordinary scan. Suspension, coercion and exceptions occur before
the shared join helper runs. A private loop that can append the pieces
directly keeps that optimization.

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

## Premeasuring literal chunks

A follow-up used the same standalone and application drivers, three
alternating warmed pairs on CPU 3, and `8aa35ea5b` as the baseline.
These are median instructions per row. The standalone rows consumed
the length and an indexed character of each result.

| Standalone template | Whole before | Whole after |
| --- | ---: | ---: |
| Article above | 3,175 | 2,512 |
| Longer article | 5,562 | 4,266 |
| Latin-1 literals | 2,411 | 2,051 |
| Mixed wide literals | 2,730 | 2,446 |
| Adjacent substitutions | 2,410 | 2,448 |

Runtime linking reduced the article from 3,345 to 2,677 instructions
and the mixed wide case from 2,906 to 2,622. Standalone allocation
traffic was unchanged. The article kept the same 32 MiB median process
peak RSS. The ordinary scan pays for the extra helper arguments and
variable step. In the adjacent case the increase was 1.6%.

The comparison also included the short-field split and empty-field
join changes. The first section of the application workload fell
from 40,659 to 38,690 instructions per product. The complete workload
fell from 314,998 to 308,874 instructions and from 19,366 to 17,500 GC
bytes per product. For four runs, end-of-run resident GC memory rose
from 12.22 to 12.51 MiB and median process peak RSS rose from 42 to
43 MiB. Post-collection occupancy was 2.16 MiB in both.

In a separate 1,000-render CatalogPage loop after initialization,
counters recorded zero calls to these template, array join and split
helpers. Both builds used about 694,000 instructions and 71,928 GC
bytes per render. The encoded template helper bodies in this module
grew from 502 to 538 bytes. The integrated module grew from 3,893,656
to 3,895,156 bytes, including unrelated compiler changes. A control
restoring only the three string operations and keeping the extra helper
declaration with a stub attributed about 544 bytes to these changes
after stripping custom sections.

A four-client HTTP probe exercised short and large outputs, Unicode,
empty literal chunks, sparse array entries, nulls and a converting
object. The host, whole-linked VM and runtime-linked VM returned all
96 expected response bodies and headers, from 136 to 298,453 bytes.
