# Copying compact objects in linked modules

The linked runtime can use [guarded for-in copies](guarded-for-in-copies.md)
and [direct construction with a final named assignment](compact-property-guards.md).
Both optimizations operate on lowered JavaScript. The compiler accepts the
unit's local string comparisons and truth tests, and preserves the relocated
operands for both the appended key and the write site's address. Literal
filters still require static string offsets. A linked unit can use the
guard with live Tier 2 enabled. The original loop remains available on
a miss, with the usual instrumentation. Whole-program receiver guards
remain disabled during live compilation to keep repeated reads visible
to the slot hoister.

## Sharing code and owning proofs

The runtime provides the checks for full copies, filtered copies and fresh
construction. A unit with a matching loop supplies its own literal tests
and a lazy table of 64 proofs, with 1,024 bytes of integer payload. Only
successful training allocates this table. The table has no object or string
references. Two units can assign the same plan number to different literal
tests on the same source shape without reusing one another's results.

The ordinary helper can ask the unit to train a proof after checking both
objects, their shared prototype, the key snapshot and the shape ID. The
private return value `-3` denotes this case. No user code runs between the
checks and training. A successful training attempt retries the helper.
Otherwise execution resumes at the original loop. Direct construction can
only consume a proof. The ordinary path handles its misses.

## Measurements

A diagnostic build compiled the same linked renderer with this lowering
enabled and disabled, with the same shared runtime and separate warm caches.
Paired runs used CPU 4 and the 4,000 minus 1,000 render delta. The first
two rows use nine alternating pairs each. The larger page was repeated
because cycle counts varied on the shared host.

| Products | Instructions before | Instructions after | Cycles before | Cycles after | GC bytes before | GC bytes after |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 513,871 | 488,765 | 138,073 | 131,292 | 28,121 | 27,801 |
| 12 | 1,379,265 | 1,310,582 | 359,013 | 341,641 | 75,299 | 74,403 |
| 96 | 10,545,591 | 10,016,121 | 2,802,719 | 2,732,711 | 570,518 | 563,576 |

The 96-product row combines 20 pairs. The medians show 4.9–5.0% fewer
instructions per render across the three sizes. The cycle counts are
more sensitive to the host.

After 4,000 renders with 12 products, seven warm pairs gave median
resident Wasm GC bytes of 5,763,072 before and 5,730,304 after. Both
runs made 71 minor collections. Median process peak RSS went from 48
to 45 MiB, including mapped code.

The affected unit grew from 228,113 to 229,492 bytes (+0.60%), including
888 bytes of additional code. A prototype with private helpers grew by
5,791 bytes, partly from moving past the padding for imported globals.
Moving the common code into the shared runtime added 1,318 fixed bytes
(2,238,978 to 2,240,296 bytes stripped), measured by removing the helpers
and exports from the runtime and reassembling both versions. Units
without matching loops need no additional imports.

The whole-module-sites regression runs two modules with the same input
shapes but different filters and appended keys. Both units call the
shared construction helper. Exact output matched in both linking modes
for this module graph, seven object fixtures and four HTML cases covering
the three table sizes and an escaped title.
