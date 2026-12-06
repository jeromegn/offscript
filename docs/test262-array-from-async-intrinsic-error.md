# Array.fromAsync intrinsic errors

`Array.fromAsync` now captures its realm's `TypeError` during runtime setup and
keeps its implementation bindings in a private closure. Algorithm-generated
errors therefore use the intrinsic constructor even if application code later
replaces the global `TypeError` binding. The added capture is shared by calls;
it does not allocate a new wrapper on each call.

All three focused `array_from_async` tests passed, including a regression that
replaces the global constructor before triggering invalid-mapper and
non-callable-iterator errors. The complete pinned method directory had 158/186
passing variants both before and after; 28 were unsupported by the compiler,
with no status changes. The fixed core and Annex B sample also had no status
changes and remained at 462/559 passes. These are targeted regression checks,
not an overall ECMAScript coverage figure.

A Offscript-only guest-timed probe used precompiled Wasm, two warmups and three
alternating measured pairs. Array-like and iterable conversions at 16 and 512
items produced matching checksums and values. Guest times ranged from 0–2 ms
for small workloads and 7–12 ms for large workloads; no apparent slowdown was
seen, but the millisecond clock and few samples limit the conclusion. Cold CLI
wall time was roughly 2.55–2.66 seconds per invocation on both versions and
is not a standalone measurement of initialization. Matching Wasm programs grew
by 1,861 bytes. Live or retained runtime memory was not separately measured.
