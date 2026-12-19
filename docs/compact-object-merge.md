# Merging compact objects and reading entry pairs

## Repeated layouts

Two objects with complete compact shapes and default data slots can be
merged without looking up every name on every call. The source must have
no symbol properties. The target must be extensible. Updating a matching
layout copies the values directly.

For different shapes the runtime probes at most two adjacent slots in an
eight-slot cache. The key includes the source and destination shape IDs
and any excluded name. A miss builds a plan from the ordinary transitions.
Every included key either overwrites an existing slot in place or appends
one slot. A failed transition leaves the target unchanged.

`Object.assign` also checks that new keys cannot trigger an inherited
setter or fail against a read-only prototype property. A successful proof
requires a null prototype or a plain terminal object lacking every source
key. It is valid only for the same watched parent and positive watch
epoch. Mutating a watched destination invalidates structural observations
when its layout changes. Intrinsic prototypes keep their indexed-property
invalidation path. Spread and rest define own data properties, so they
do not depend on inherited setters. The single-exclusion rest path copies
the prefix and suffix around the omitted slot.

Disjoint layouts use a bulk copy. Overlaps use the slot map and always read
live values. Integer property names can be installed in slot order because
no user code runs during the transfer and observable enumeration sorts
indices first. Relative string insertion order is preserved. Accessors,
proxies, symbol sources and unusual descriptors keep the ordinary path.

## Entry arrays

`Object.fromEntries` reuses the array iteration checks for plain arrays.
The array must retain the original iterator method and its intrinsic next
method. For up to 64 entries the runtime reads the first two fields of
each pair directly. A pair may be a dense array or a compact object with
own data properties `0` and `1`. Primitive string and number keys qualify.
A hole, an accessor or an observable conversion resumes the ordinary
iterator at the first unconsumed entry. The generic path handles exceptions
and `IteratorClose`. A speculative layout mismatch starts over with an
untouched result.

The runtime caches one complete layout. It checks every name against
that shape before publishing the fresh backing array. Duplicate keys
and layout changes use ordinary compact stores.
The cache stores no pair or value references. The next shape census
clears both this shape and the merge table. The table holds at most
eight layouts, 48 integer words and 512 one-byte slot indices. The
arrays are allocated on first use. They cost 784 GC bytes in this build.
The runtime adds four mutable reference globals in total.

## Measurements

Each whole-link script ran in a fresh process on CPU 4 with a warm native
code cache. The tables show medians over seven pairs in alternating order.
For each case the cost of 5,000 calls was subtracted from that of 20,000
calls and the difference divided by 15,000. Each call reads two fields of
the result and contributes to a checksum. The control restores the earlier
API bodies in the same Wasm module and stubs the new helper bodies. Both
sides retain the same helper declarations and globals.

Assign starts with an empty target except in the same-layout case,
which overwrites the existing target. Spread always uses a fresh result.
The overlapping sources share half their names. Three-source cases merge
two disjoint sources followed by a third overlapping the first. With 32
fields per source that produces 80 keys, so the last source exceeds the
64-slot limit and exercises the ordinary fallback. The pairs case creates
the input once with `Object.entries`. The round trip includes both calls
in each iteration.

| Operation | Fields per source | Instructions per call | Saved | Cycles per call | GC bytes per call |
| --- | ---: | ---: | ---: | ---: | ---: |
| Assign one source | 1 | 1,622 → 1,505 | 7.2% | 370 → 350 | 104 → 72 |
| Spread one source | 1 | 868 → 796 | 8.3% | 180 → 192 | 96 → 96 |
| Assign disjoint | 1 | 2,206 → 1,967 | 10.8% | 503 → 411 | 104 → 72 |
| Spread disjoint | 1 | 1,322 → 1,143 | 13.5% | 282 → 255 | 96 → 96 |
| From pairs | 1 | 2,901 → 1,368 | 52.8% | 788 → 328 | 304 → 80 |
| Assign overlap | 4 | 3,434 → 2,196 | 36.1% | 753 → 488 | 176 → 136 |
| Spread overlap | 4 | 2,117 → 1,401 | 33.8% | 430 → 326 | 168 → 160 |
| Rest without first key | 4 | 1,722 → 1,242 | 27.8% | 367 → 258 | 128 → 104 |
| From pairs | 4 | 6,077 → 1,669 | 72.5% | 1,529 → 382 | 520 → 80 |
| Entries round trip | 4 | 6,996 → 2,814 | 59.8% | 1,672 → 710 | 864 → 424 |
| Assign one source | 16 | 3,521 → 1,519 | 56.9% | 1,334 → 396 | 168 → 136 |
| Spread one source | 16 | 1,119 → 807 | 27.9% | 264 → 251 | 160 → 160 |
| Assign disjoint | 16 | 9,868 → 2,376 | 75.9% | 2,159 → 610 | 320 → 288 |
| Spread disjoint | 16 | 4,394 → 1,574 | 64.2% | 1,057 → 447 | 312 → 312 |
| Assign overlap | 16 | 8,245 → 2,620 | 68.2% | 1,785 → 639 | 320 → 256 |
| Spread overlap | 16 | 4,538 → 1,817 | 60.0% | 1,004 → 472 | 312 → 280 |
| Assign same layout | 16 | 3,865 → 1,146 | 70.3% | 876 → 237 | 32 → 0 |
| Spread same layout | 16 | 4,230 → 1,072 | 74.6% | 947 → 274 | 160 → 160 |
| Assign three sources | 16 | 14,683 → 3,431 | 76.6% | 3,078 → 812 | 592 → 472 |
| Spread three sources | 16 | 7,845 → 2,549 | 67.5% | 1,699 → 618 | 592 → 504 |
| Rest without first key | 16 | 4,444 → 1,226 | 72.4% | 981 → 268 | 344 → 152 |
| From pairs | 16 | 19,163 → 3,198 | 83.3% | 4,510 → 682 | 1,600 → 128 |
| Entries round trip | 16 | 21,201 → 5,243 | 75.3% | 5,002 → 1,145 | 2,760 → 1,288 |
| Assign disjoint | 32 | 18,539 → 2,577 | 86.1% | 3,733 → 635 | 504 → 472 |
| Spread disjoint | 32 | 7,452 → 1,778 | 76.1% | 1,592 → 455 | 496 → 496 |
| Assign overlap | 32 | 14,826 → 3,146 | 78.8% | 3,141 → 781 | 504 → 416 |
| Spread overlap | 32 | 7,738 → 2,344 | 69.7% | 1,719 → 607 | 496 → 440 |
| Assign three sources | 32 | 78,129 → 63,838 | 18.3% | 15,943 → 13,302 | 4,272 → 4,272 |
| Rest without first key | 32 | 7,599 → 1,411 | 81.4% | 1,635 → 370 | 552 → 216 |
| From pairs | 32 | 36,430 → 5,464 | 85.0% | 8,572 → 1,182 | 2,960 → 192 |
| Entries round trip | 32 | 39,821 → 8,740 | 78.1% | 9,205 → 1,938 | 5,208 → 2,440 |

The 16-field disjoint assign example measured 1,095,150 → 1,097,980 bytes of Wasm
after round-tripping both modules through the text format. This isolates
the cost of the new function bodies. Seven sampled process runs gave the
following medians at 16 fields. File-backed residency varies between runs.

| Operation | Peak RSS KiB | Anonymous at peak KiB | Native artifact bytes |
| --- | ---: | ---: | ---: |
| Assign disjoint | 34,964 → 34,932 | 9,880 → 9,684 | 6,433,544 → 6,441,736 |
| Assign overlap | 33,564 → 32,588 | 9,876 → 9,440 | 6,433,544 → 6,441,736 |
| From pairs | 34,116 → 32,228 | 9,908 → 7,688 | 6,433,528 → 6,441,720 |
| Rest without first key | 33,584 → 32,564 | 9,880 → 8,848 | 6,433,680 → 6,441,872 |

Small fallback cases still pay for the initial guards. Additional paired
measurements gave these changes in instructions per call.

| Input | Change |
| --- | ---: |
| Assign from two sources rotating among four layouts | -15.5% |
| Assign from a two-field source with an accessor | +3.1% |
| Assign from a proxy | +0.6% |
| Assign from a source with a symbol property | +1.3% |
| From two numeric pairs | -50.3% |
| From two object records | -70.3% |
| From two plain pairs then a key with a custom conversion | -22.1% |

Both linkage modes were checked with a 2 MiB GC heap, including repeated
layout changes, non-extensible targets, inherited setters, proxy calls,
iterator changes and close behavior. A separate concurrent host check
verified exact bodies, statuses and application headers for 24 responses
with four clients and two workers. A direct runtime check installed a
prototype setter through `eval` after warming the merge cache.

## Application impact

The focused loops measure the object operations in isolation. The existing
`app-functional` workload also sorts, filters and renders nested records.
Seven alternating whole-link pairs with matching output, subtracting one
iteration from four, measured 272,529,317 → 270,570,131 instructions per
iteration (0.7% fewer) and 15,759,019 → 15,597,419 GC bytes. Median cycles
were 69.7 → 70.5 million with substantial variation. These measurements
do not establish a speedup for the full application.
