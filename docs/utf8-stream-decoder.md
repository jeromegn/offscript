# Resuming the UTF-8 decoder after a split sequence

A pending continuation or a malformed byte can send an otherwise ASCII
chunk through the scalar decoder. Previously it handled every subsequent
byte separately. Validation could also allocate a full UTF-16 scratch
array, discard it, allocate a byte array, then allocate a second UTF-16
array to hold a replacement character.

The decoder resumes bulk copying or widening at the next ASCII run. It
checks that no continuation is pending and that there are two ASCII bytes
and at least 16 bytes left. Invalid continuation bytes still return to the
input, so the decoder handles each maximal subpart according to its usual
replacement or fatal-error policy. This works for both packed GC arrays and
linear-memory backing stores.

On failed validation the UTF-16 scratch array holds the leading ASCII run.
The fallback reuses those units and overwrites the remainder of the array.
Without pending input a byte can produce at most one UTF-16 unit. Starting
with a pending scalar requires room for two extra units. That case retains
the byte-first path, which widens in bulk only when necessary. A trailing
partial sequence can leave a Latin-1-only prefix, which is packed before
returning. No new buffers are kept in the streaming decoder between calls.

## Measurements

A temporary Wasm entry point reset the decoder, submitted any split prefix
with streaming enabled and checked each decoded length. Only the two
decoder bodies changed in the paired module. Each row gives the median of
three warmed 4,000-minus-1,000 iteration measurements on a single core.
The encoded module for the split emoji grew from 1,579,126 to 1,579,377
bytes. These are decoder measurements, excluding sockets and application code.

| Input around 8 KiB | Instructions before | After | GC bytes before | After |
| --- | ---: | ---: | ---: | ---: |
| Split 🚀 then ASCII | 642,002 | 16,539 | 24,744 | 24,720 |
| Split é then ASCII | 624,190 | 8,283 | 8,328 | 8,304 |
| ED A0 80 between ASCII halves | 400,162 | 19,515 | 41,072 | 16,440 |
| Incomplete final scalar on flush | 156,638 | 22,971 | 41,064 | 16,440 |
| Repeated 12 ASCII and FF | 658,367 | 202,534 | 41,112 | 16,456 |
| Complete ☀ then ASCII | 15,095 | 15,107 | 16,440 | 16,440 |

The direct CLI boundary fixture covers split BOMs, supplementary scalars,
invalid continuations, replacement, fatal reset, offsets, resizable and
large buffers. It passed 1,967 cases with whole-program and runtime linking.
An additional deterministic comparison of 1,200 chunked inputs returned
identical text and error names before and after the change.
