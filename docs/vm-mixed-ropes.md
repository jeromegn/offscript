# Mixed-width strings in VM responses

A batch of HTTP replies can form one rope. One non-Latin-1 character used
to force the VM to flatten the whole tree into UTF-16, then convert it back
to UTF-8. This penalty grew with the amount of surrounding ASCII.

The linked VM keeps the direct copy for shallow Latin-1 strings. For other
ropes it asks the runtime to encode into private, reusable storage and publishes
the bytes only on success. The runtime carries a pending high surrogate across
leaves and clears every queued reference on success and fallback. The general
encoder handles deep trees, insufficient output space and the conservative
three-byte bound for non-ASCII spans. A partial narrow write also falls back.

The buffer starts at 64 KiB on first use. Only a mixed tree longer than
65,536 UTF-16 units and at most 262,144 units can trigger growth to 256 KiB.
The larger buffer costs up to 192 KiB extra per worker until instance teardown.
Batch size matters because several small replies can cross that threshold.

## Isolated measurements

One linked VM worker pinned to CPU 6 served eight concurrent clients. Each
body was a balanced tree of 64-unit leaves with a single sun character in
the first leaf and ASCII elsewhere. Each pair ran in ABBA order with two
starts per build and three warm intervals per start. Rows report the median
of the two per-start medians. The first pair isolates the mixed encoder.
The remaining rows compare the 64 KiB implementation with lazy growth.

| Change | UTF-16 units per body | Requests/s before | Requests/s after | Instructions/request before | After |
|---|---:|---:|---:|---:|---:|
| Mixed encoder | 4,096 | 47,933 | 56,764 | 231,339 | 146,519 |
| Larger buffer | 16,384 | 23,803 | 35,097 | 744,946 | 408,347 |
| Larger buffer | 32,768 | 14,441 | 23,433 | 1,426,341 | 758,516 |
| Larger buffer | 65,536 | 7,871 | 7,887 | 2,788,654 | 2,780,544 |

At 16,384 units the larger buffer changed throughput by −0.1% for ASCII
and −0.4% for dense emoji. During load the measured process PSS was 3–4 MiB
higher in the larger-buffer runs. A separate paired measurement after idle
gave 112.6–112.8 MiB before and 112.8–112.9 MiB after.

Boundary checks compared 5,184 responses byte for byte against independently
encoded strings, including lone surrogates, pairs split across leaves,
Latin-1 and mixed scripts. This included 3,456 requests with a 2 MiB heap
at concurrency one and four and 1,728 with a 16 MiB heap at concurrency 12.
