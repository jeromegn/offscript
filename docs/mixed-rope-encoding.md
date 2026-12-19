# Encoding mixed-width strings

A concatenation that contains a single UTF-16 fragment can otherwise
require a full UTF-16 copy before UTF-8 encoding. For a 2,048-unit result,
that copy alone uses 4,096 payload bytes. It also widens ASCII fragments
that the encoder could simply copy.

The TextEncoder path walks a rope in order using the codec's existing
64-entry stack. It copies ASCII spans directly and sends the remaining
leaves through the same encoder as flat strings. A high surrogate at a
leaf boundary waits for the next nonempty leaf. An unpaired surrogate
produces U+FFFD. The traversal clears all stacked references on return.
There are no callbacks during staging.

- `encode` stages at most 65,536 UTF-16 units. The byte workspace is at
  most three bytes per unit. The result owns exactly the bytes written.
- `encodeInto` uses the staged path for at most 4,096 units when the
  destination has more bytes than there are source units. If the last
  scalar cannot fit, the copy ends at a UTF-8 boundary. Counting the
  omitted leading bytes, with an extra unit for each four-byte scalar,
  gives the UTF-16 read count.
- Deeper trees and other sizes use the existing encoder. Narrow ropes
  keep their one-byte path. The same private workspaces serve successive
  calls, with at most 12 KiB each retained for bytes and UTF-16 units.
  A larger workspace is temporary. No returned view aliases a workspace.

## Focused measurements

Each whole-program iteration assembled a new string from fragments and
called `encodeInto` on a view starting three bytes into its buffer. The
view held one more byte than the number of source units. These are
medians of seven alternating pairs on one pinned CPU, using the difference
between a short and a long warmed run. Values include string construction
and the view. The 2,048-unit case used 366 and 3,660 iterations.

| Contents | Instructions before → after | Cycles before → after | GC bytes before → after |
| --- | ---: | ---: | ---: |
| 16 × 128 units, one wide fragment | 52,654 → 16,228 | 12,156 → 3,323 | 5,104 → 992 |
| 16 × 128 units, mixed wide fragments | 56,540 → 20,319 | 12,974 → 4,394 | 5,103 → 992 |
| 16 × 128 units, isolated surrogates | 58,976 → 22,777 | 13,455 → 4,734 | 5,104 → 992 |
| 8 × 512 units, one wide fragment | 80,676 → 10,592 | 19,682 → 2,335 | 8,751 → 544 |

The first fixture's Wasm grew from 1,115,454 to 1,116,661 bytes.
A separate check compared UTF-16 consumption, UTF-8 output and sentinel
bytes outside partial views against an independent encoder in 1,792
cases on each link. The regression in `tests/js/text-encoder-rope.js`
covers a pair across two leaves, incomplete destinations and reuse of the
private workspace. These figures describe encoding work in isolation.
