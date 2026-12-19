# Compact object snapshots

`Object.keys` copies the ordered name references into a new result with a
single bulk array operation for two or more keys. The caller can write to
the result without changing the shape's cached names.

For a complete plain shape with default data attributes, `Object.values`
can copy the slots directly when there are no index keys. `Object.entries`
can zip them with the names. Two runtime i32 globals remember the last
positive shape ID and its ordering decision. Positive IDs are private to
one runtime, immutable and never reused, even after a shape census. A
new layout or a nonpositive ID cannot reuse the decision. The cache
retains no objects, strings or arrays.

A digit at the start of a key could indicate an array index. In that case
the runtime traverses the ordered name snapshot and reads each value
with the checked slot hint used by `for...in`. A missing or stale hint
takes the normal lookup. A one-key snapshot always agrees with slot order.
Symbol properties are separate and omitted. Proxies, wrappers, getters
and nondefault attributes keep general reflection, including descriptor
rechecks after each observable read. Every returned entry is a fresh
array with exactly two backing cells, so growing one pair leaves all
other pairs untouched.

## Cost

A pinned CPU ran seven alternating pairs of warmed whole-link scripts.
Each script reads the first returned element and the length and checks a
checksum. The numbers below divide the difference between 80,000 and
20,000 calls by 60,000. The control restores the previous helper bodies
in an otherwise identical Wasm module. GC bytes count allocation traffic.

| Operation | Source keys | Instructions per call | Saved | Cycles per call | GC bytes per call |
| --- | --- | ---: | ---: | ---: | ---: |
| keys | 1 ordinary | 905 → 901 | 0.4% | 220 → 214 | 72 → 72 |
| values | 1 ordinary | 984 → 979 | 0.5% | 229 → 227 | 72 → 72 |
| entries | 1 ordinary | 1,172 → 1,137 | 2.9% | 280 → 267 | 144 → 136 |
| keys | 16 ordinary | 1,149 → 977 | 15.0% | 285 → 234 | 136 → 136 |
| values | 16 ordinary | 1,308 → 1,026 | 21.5% | 298 → 252 | 136 → 136 |
| entries | 16 ordinary | 3,067 → 2,320 | 24.4% | 697 → 586 | 1,288 → 1,160 |
| keys | 48 ordinary | 1,765 → 1,092 | 38.1% | 441 → 265 | 264 → 264 |
| values | 48 ordinary | 2,031 → 1,141 | 43.8% | 466 → 287 | 264 → 264 |
| entries | 48 ordinary | 7,314 → 5,017 | 31.4% | 1,654 → 1,346 | 3,720 → 3,336 |
| values | 4 ordinary + 2 indices | 6,870 → 1,503 | 78.1% | 1,357 → 333 | 216 → 88 |
| entries | 4 ordinary + 2 indices | 7,438 → 1,852 | 75.1% | 1,516 → 396 | 648 → 472 |
| values | 16 ordinary + 2 indices | 17,938 → 2,462 | 86.3% | 3,491 → 508 | 360 → 136 |
| entries | 16 ordinary + 2 indices | 19,517 → 3,431 | 82.4% | 3,931 → 744 | 1,656 → 1,288 |
| values | 48 ordinary + 2 indices | 48,160 → 5,157 | 89.3% | 9,307 → 1,011 | 744 → 264 |
| entries | 48 ordinary + 2 indices | 52,444 → 7,827 | 85.1% | 10,652 → 1,716 | 4,344 → 3,464 |

Restoring the original helper definitions and removing the new globals
in a Wasm round trip gave 1,090,064 bytes before and 1,090,168 after.
For entries with 16 ordinary names and two indices, median sampled peak
RSS was 33,712 → 33,552 KiB, including 9,896 → 9,880 KiB of anonymous
pages. Mapped native code files measured 6,861,200 → 6,861,200 bytes. Residency
includes file-backed pages and varies across runs. The measurements
cover these APIs only. They do not predict whole-application throughput.
