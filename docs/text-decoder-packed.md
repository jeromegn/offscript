# Four-byte windows in the UTF-8 decoder

A UTF-8 scalar takes one to four bytes. The decoder reads at most four
bytes of the selected view, tests lead and continuation bits in one word,
then checks the decoded value for overlong forms, surrogates and the
Unicode limit. The final one to three input bytes are read at their exact
width and zero extended. Padding cannot satisfy a continuation test. The
decoder never consumes padding as a new ASCII scalar.

This kernel runs only when the previous chunk ended between scalars.
An unfinished prefix and any malformed input still use the streaming
decoder, including its fatal and replacement behavior. When the first
invalid sequence follows ASCII, the fallback resumes after a prefix that
the kernel already copied. In particular, an invalid two-byte lead after
one ASCII byte must leave that byte in the output before falling back.

A four-byte window can also represent two adjacent two-byte scalars.
After rejecting overlong leads in either half, the decoder extracts both
UTF-16 units together. A pair of ASCII bytes or an ASCII byte before a
two-byte scalar can also share one write. Long ASCII runs still use the
existing bulk scan and copy. The same rules apply to GC arrays and linear
memory. Shared and external buffers retain their existing snapshot rules.

## Ownership

The initial wide decoding buffer has room for one UTF-16 unit per byte.
When the result fits Latin-1 or occupies less than three quarters of this
buffer, the decoder copies the live prefix into its own smaller array.
Only then can the original wide buffer be reused. The decoder keeps one
array of at most 6,144 UTF-16 units per instance, or 12 KiB of payload.
It removes that array from the pool before writing to it. A wide result
can take ownership directly. This also protects returned strings if the
streaming fallback takes ownership after an invalid byte.

HTTP and TextDecoder share this buffer. The separate encoder retains up
to another 12 KiB of byte storage. Both buffers are allocated on demand
and contain scalar data only.

## Measurement

Seven alternating warmed pairs measured the linked runtime on one pinned
core. Each loop decodes four prebuilt offset views of slightly different
lengths. The counts subtract a shorter run from a run with four times as
many iterations, using identical output checksums and cached native code.

| Input | Instructions before | After | Change | GC bytes before | After |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1,024 Latin-1 units | 64,124 | 34,503 | −46.2% | 5,204 | 1,096 |
| 1,024 units of repeated café | 45,272 | 29,492 | −34.9% | 3,656 | 1,092 |
| 2,048 wide units | 173,060 | 131,019 | −24.3% | 16,466 | 4,168 |
| 1,024 emoji | 107,988 | 83,889 | −22.3% | 12,360 | 4,164 |
| 6,000 wide units | 504,197 | 378,257 | −25.0% | 48,082 | 48,082 |
| Mixed HTML | 59,754 | 52,264 | −12.5% | 8,930 | 8,930 |
| 1,024 Latin-1 units in linear memory | 51,839 | 29,890 | −42.3% | 5,204 | 1,096 |

Cycle reductions ranged from 17% for the HTML to 48% for Latin-1.
The ASCII control showed +0.35% instructions and +9.1% cycles in the
shorter run. A 17-pair repeat using 10,000 and 40,000 iterations showed
−0.07% instructions and −1.9% cycles. ASCII still uses its direct copy.

The linked runtime grew 617 Wasm bytes and 4,416 native artifact bytes.
In a 24,000-call wide-string run, minor collections fell from 94 to 24.
Resident GC heap held at 4,661,248 bytes. The median sampled process peak
rose from 40,996 to 45,440 KiB. File-backed RSS accounted for 4,432 KiB of
that increase, while anonymous RSS went from 9,736 to 9,744 KiB. A larger
input beyond the workspace limit also showed a 5 MiB file-backed increase.
These results include the entire CLI process and its mapped artifacts.
