# Reading a compact object during enumeration

After binding and capture lowering, the compiler can recognize an ordinary
`for (const name in obj)` loop whose first expression reads `obj[name]`.
The receiver and key must be direct, distinct Wasm locals. Replacing
the receiver in the loop or computing a key before the read keeps the
original operations. Lazy captures, scope resolution and TDZ checks do
not meet the direct-local requirement.

The standard enumeration helper still selects the snapshot or iterator,
including prototype watches and proxy behavior. The cursor requires
the very same snapshot as the shape's cached own names, all-default data
properties and a complete layout. Array indices sort before ordinary
names. A multi-key snapshot starting with a digit might therefore disagree
with slot order and goes through the regular read.

The accelerated read checks that the captured shape is still current
before loading the live value at the loop index. The existing deletion
epoch, key validation, key assignment and control flow all remain in
place. If a callback changes a descriptor or deletes a property, the
following iteration can use ordinary computed access. Each compiled
module specializes at most 24 loops. A site uses a few Wasm locals and
shares the existing shape-name cache. It adds no persistent object roots.
A linked unit requires the cursor helper in the shared runtime.

## Exact reductions

For the complete body `total += obj[name]`, or its subtraction,
multiplication or division counterpart, a local accumulator can stay in
a floating-point register. The loop preserves the original order of
operations. Each operand must be a primitive Number. The accumulator and
last key become visible only after every operand passes. If any operand
fails, the untouched ordinary loop starts at the first key. This keeps
string addition, BigInt arithmetic, throwing accessors and coercions in
their original order. An empty snapshot leaves both locals alone.

## Measurements

Seven alternating warmed pairs ran on one isolated CPU. Each script
checks a checksum over 125,000 or 500,000 scans of the same object.
The table reports the median difference per additional scan with the
compiler pass disabled and enabled in the same binary.

| Work per scan | Link | Instructions | Saved | Cycles |
| --- | --- | ---: | ---: | ---: |
| Sum 16 numbers | whole | 2,121 → 610 | 71.2% | 365 → 111 |
| Sum 16 numbers | runtime | 2,423 → 649 | 73.2% | 452 → 113 |
| Count 16 defined values | whole | 2,351 → 1,720 | 26.8% | 403 → 340 |
| Count 16 defined values | runtime | 2,758 → 1,869 | 32.2% | 487 → 354 |
| Switch on 10 names | whole | 4,633 → 4,135 | 10.7% | 785 → 692 |
| Switch on 10 names | runtime | 5,287 → 4,722 | 10.7% | 943 → 829 |

With the cursor alone, summing 16 numbers took 1,523 instructions in
whole-link mode and 1,596 in runtime-link mode. Keeping the accumulator
unboxed provided the rest of the gain. The whole-link sum module grew
from 1,518,289 to 1,518,646 bytes. The mapped native artifact grew by
256 bytes. Median sampled peak RSS moved from 29,328 to 29,724 KiB and
the anonymous component from 6,216 to 6,208 KiB. The warmed integer
benchmark allocated no additional GC bytes in either version.

These are loop measurements. Extending the match to lazy captures
raised instructions in the 12-product SSR script by about 0.28% in
whole-link mode. The direct-local restriction leaves that renderer loop
alone. With that loop restored in an isolated Wasm comparison, the
difference was 693,710 to 693,719 instructions per render, effectively
unchanged. The focused regression covers changes to the key, receiver,
slots and descriptors, nested loops, iteration order, proxy traps,
coercions and abrupt completion.
