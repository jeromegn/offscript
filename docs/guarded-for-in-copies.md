# Copying ordinary objects with for-in

A common JavaScript loop copies the enumerable properties of a source into
an empty object, optionally pulling out a few fields along the way.

```js
const result = {};
let first, last, key;
for (key in source) {
    if (key === 'first') first = source[key];
    else if (key === 'last') last = source[key];
    else result[key] = source[key];
}
```

The compiler recognizes the lowered operations in
`src/object_cse/for_in.rs`. The key and every destination must be distinct
Wasm locals. The pass runs after local binding and capture lowering. An
observable scope read or write, a temporal dead zone check, another
expression or a different loop body keeps the ordinary code. Live Tier 2 keeps
the original sites. [Linked units](linked-object-copies.md) can use the
same guards when the shared runtime supplies the helpers.

## Guards and result

The fast path requires an ordinary compact source with a complete cached
key snapshot and default data attributes, an empty extensible compact
target, and a shared terminal prototype with no enumerable properties.
The watched prototype must also lack **every** transferred key. This
excludes inherited setters, read-only properties and the usual
`__proto__` accessor. A proxy, getter, integer-like name, descriptor change
or failed proof takes the original loop before any assignment. Nullish
sources leave the loop binding and destination untouched.

A full copy adopts the source shape and makes a private values array. For
a partial copy the helper walks the retained keys in order, constructs the
destination layout through ordinary shape transitions, and publishes
the finished array only when every transition succeeds. If the shape
budget runs out, the original loop can still run from the beginning.
Each extracted value comes directly from the current source array. A
missing field leaves its local unchanged. The loop binding receives the
last enumerated key, including when the last field was extracted.

## Lifetime and invalidation

At most 32 loops in a module specialize, with up to four literal tests
each. The scalar and general bodies can share a test list. A lazy table
holds 64 proofs of four integers each, or 1,024 bytes of payload per
module. No cache entry holds an object, shape or key string. The tag
combines the test list and a non-recycled narrow shape ID. Full string
comparisons establish the selected slots on a miss. The parent identity
and watched-chain epoch must match on every use. The shape census can
evict a snapshot, so even a proof hit checks that names are still present.
The target is checked afresh for every call.

## Measurement

An isolated run used a shared development build with the guards either
present or removed from a round-tripped copy of the same module. The
control kept the original fallback loops. Five alternating pairs ran on
CPU 4 after module initialization. Each row is a median per render from
the 4,000 minus 1,000 iteration delta. The host was shared with other
builds, so instruction counts are more reproducible than cycle counts.

| Products | Instructions before | Instructions after | Cycles before | Cycles after | GC bytes before | GC bytes after |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 350,951 | 336,041 | 99,649 | 90,689 | 27,288 | 27,096 |
| 12 | 934,361 | 898,040 | 257,742 | 243,318 | 72,880 | 72,368 |
| 96 | 7,145,673 | 6,859,431 | 1,933,761 | 1,842,608 | 552,624 | 548,752 |

On the 12-product path 139 copy loops per render took the fast path.
General enumeration remained in the renderer, with 125 snapshots and
201 computed reads. After 4,000 renders the Wasm GC heap had 5.44 MiB
resident in both versions, with 69 minor collections. Median warmed
process peak RSS was 49 MiB in the control and 43 MiB with the guards.
Process RSS includes mapped code and can vary with page residency.

Removing the guards, helpers and proof global from a stripped Wasm copy
gave an estimated code cost of 1,353 bytes for the script bundle and
1,292 bytes for the HTTP bundle. The minimal example added no code.
The `guarded-for-in-copies` regression covers mutation, aliasing, ordered
keys, observable accessors, prototype invalidation and binding lifetime.
Both link modes returned byte-identical HTML for 4, 12 and 96 products
and for the escaped-title fixture.
