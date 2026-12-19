# Splitting short field lists

Splitting a string on a single character often produces one field or a
pair. A path such as `seller.name` needs only the first match and the
knowledge that the remaining text contains no separator.

For a one-byte backing array and a separator of one byte-sized UTF-16
unit, `String.prototype.split` keeps the first two match positions in
locals. It stops searching when it reaches the requested limit. For one
or two fields it builds the result with the same three-cell storage as
a small array literal. Each call returns a fresh array. Unused cells
carry the normal hole marker, so growing the array does not reveal
extra own properties.

If more fields are needed, the runtime records both positions in the
ordinary offsets array and continues after the second match. Searches
use absolute positions in the backing array. Substring boundaries stay
relative to the view. The normal substring rules still decide whether
to copy or share the underlying text. Custom split methods, conversion
order, empty separators and multi-unit separators retain their existing
paths.

## Measurements

The driver split 1,024 keys per batch on a period and consumed the
result length and the length of the first field. It compared 46 and
230 batches. Each figure is a median per split from three alternating
warmed pairs on CPU 3 against `8aa35ea5b`. The measurements used whole
linking. GC bytes count occupied and reclaimed bytes.

| Input | Instructions before | Instructions after | GC bytes before | GC bytes after |
| --- | ---: | ---: | ---: | ---: |
| Plain keys | 1,279 | 1,116 | 152 | 72 |
| Dotted pairs | 1,762 | 1,594 | 252 | 172 |
| Three plain keys per pair | 1,441 | 1,270 | 180 | 100 |
| Four fields | 2,130 | 2,100 | 224 | 224 |

With runtime linking plain keys fell from 1,093 to 936 instructions
and dotted pairs from 1,573 to 1,411. The 80-byte saving per short
split is the omitted temporary array, including its GC header. The
encoded split wrapper and implementation grew from 1,276 to 1,511
bytes. Longer results still allocate an offsets array and can grow it.
A separate four-to-twenty-batch run with 70 to 100 separators per key
kept allocation traffic at 1,432 bytes per split.

At 230 batches of plain keys, median process peak RSS stayed at 32 MiB
and end-of-run resident GC memory stayed at 4.25 MiB. The change saves
temporary allocations without shrinking the live key data.
