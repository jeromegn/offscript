# URL IDNA data generation

`src/url_idna_17.bin` is generated Unicode data, not implementation source.
It contains 9,339 ranges and 21,968 mapping bytes, totalling 134,040 bytes.
The version matches the engine's existing ICU4X Unicode 17 normalizer.

Download these official Unicode data files into `target/web-url/unicode/`:

| File | SHA-256 |
| --- | --- |
| [IdnaMappingTable.txt](https://www.unicode.org/Public/17.0.0/idna/IdnaMappingTable.txt) | `87f05505dc026fdb2bff16132bdc68a8014675836882a9a2b1844540ad3be382` |
| [UnicodeData.txt](https://www.unicode.org/Public/17.0.0/ucd/UnicodeData.txt) | `2e1efc1dcb59c575eedf5ccae60f95229f706ee6d031835247d843c11d96470c` |
| [DerivedJoiningType.txt](https://www.unicode.org/Public/17.0.0/ucd/extracted/DerivedJoiningType.txt) | `f39ebe974825d6736aee15582250307aa532b2cfab3caf3f86bd23fddc9c5c4d` |

Generate with:

```
python3 scripts/generate_url_idna.py target/web-url/unicode src/url_idna_17.bin
```

A little-endian u32 header gives the range count. Each 12-byte range contains
its first scalar, packed properties, and a mapping offset relative to the
start of the table. The following range supplies its exclusive end. Mapping
payloads contain scalar u32s. Packed properties, from low bits, are: status (2),
Mark (1), canonical combining class (8), joining type (3), bidi class (4), and
mapping scalar count (6). Valid and deviation share status 0 because URL uses
nontransitional processing; ignored, mapped and disallowed use 1, 2 and 3.
The runtime performs a binary search without decoding or allocating a table.

The existing [Unicode copyright and permission notice](../../src/ecmascript/UNICODE-LICENSE.txt)
covers these generated tables, as it does the engine's other Unicode tables.
See also [Unicode's terms](https://www.unicode.org/license.txt).
