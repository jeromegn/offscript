# Reading the ends of a concatenated string

A byte order mark check, a suffix test or a short slice used to flatten an
entire rope. The runtime now follows the leftmost or rightmost child if it
covers the requested span. It stops after 32 links. A split span, a deeper
rope or an interior read uses normal flattening. Scanning across the string
therefore still pays for at most one flattening of the root.

Offsets are in UTF-16 code units. A leaf can be a static literal, narrow
storage or wide storage with a nonzero starting offset. Slices use the
existing rules for sharing backing arrays. There is no new cache or root.

## Focused measurements

The linked CLI concatenated alternating eight-unit prefixes and suffixes
around a 4,096-unit body. Each value below is the median of nine paired
instruction counts on one pinned core, subtracting 1,000 iterations from
11,000. Allocations include the concatenation. Both versions returned the
same checksums.

| Operation | Old instructions | New instructions | Old GC bytes | New GC bytes |
| --- | ---: | ---: | ---: | ---: |
| First code unit | 3,281 | 1,903 | 4,240 | 112 |
| Last code unit | 3,308 | 1,914 | 4,240 | 112 |
| Prefix and suffix predicates | 3,535 | 2,264 | 4,240 | 112 |
| Two short edge slices | 3,525 | 2,186 | 4,352 | 224 |
| Mixed width first character and suffix slice | 56,696 | 1,975 | 8,436 | 196 |
| Slice and predicate across leaves | 3,858 | 3,899 | 4,304 | 4,304 |

The mixed width case previously widened the entire body. The cross-leaf
case shows the fallback cost. Rendering by itself sees little change.

## Shared subtrees

A concatenation can belong to more than one parent. Flattening a tree may
turn its large children into slices of the result only if the element width
is unchanged. Otherwise an unrelated narrow parent could find a UTF-16
array where its one-byte encoder expects bytes. This condition keeps the
shared node in its original representation and adds no storage.

A middle-character read of the wide parent followed by encoding the other
parent reproduced a failed Wasm cast on both links. The regression checks
both ASCII and Latin-1 children. The corresponding split VM probe verified
1,152 responses across sequential and concurrent requests after the fix.
