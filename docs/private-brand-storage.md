# Storing the first private brand on its receiver

An instance with private fields needs a brand record linking it to the
class's private environment. The record owns the values and the state of
each private slot. Checking the environment by identity keeps private names
in different classes distinct, including fields with the same spelling.

The first brand now goes directly in the property map's existing
`interner` field when that field is empty. A map can hold a private brand,
a weak table, or the full `Interner`. Reading private fields checks the
single record directly. A weak lookup treats a lone brand as an absent
entry. Symbol lookup and name lookup see no interned entries in either
single-record representation.

A second brand, a weak table, or a write requiring symbol storage or
interned strings can cause promotion. `fs_ensure_interner` transfers the
existing brand to slot zero of a two-element brand array. Values and
initialization states stay in the same record, even across side effects
of a field initializer. When the weak table came first, promotion preserves
that table and its GC registrations. The [weak collection
intrinsics](../src/intrinsics.rs) already handle a missing table by
falling back on insertion. The object and property map layouts and the
collector's weak table layout are unchanged.

The second representation costs the same as before once a receiver needs
multiple kinds of state. A receiver with just one brand avoids a 56-byte
`Interner` and a 24-byte brand array on the measured WasmGC build. The
record and both arrays for values and initialization states remain.
No cache or long-lived root was added.

## Measurements

In a diagnostic copy of generated Wasm, restoring only the previous
private and weak helper bodies isolated their effect. Warm runs used
CPU 4 on the same host and alternated the two versions for nine pairs.
Cycle measurements varied with other activity on the machine.

A class workload constructed 60,000 instances and called a method
that updates and reads three private fields. The other cases added a
derived private field and method, a symbol property or a weak map entry.
The initial GC heap was 2 MiB.

| Case | Allocation bytes per iteration | Instructions per iteration | Minor collections |
| --- | ---: | ---: | ---: |
| One brand | 389.72 → 309.72 | 6,418 → 6,180 | 44 → 35 |
| Derived class | 493.80 → 493.80 | 9,052 → 8,921 | 56 → 56 |
| Symbol | 461.72 → 461.72 | 8,654 → 8,563 | 52 → 52 |
| Weak map | 445.75 → 445.75 | 10,351 → 10,286 | 50 → 50 |

The direct case used 3.8% fewer cycles. The derived case used 4.0%
more cycles. The symbol and weak map cases were within 1%. Each Wasm
module grew by 170 bytes after a matching binary round trip.

The HTTP experiment drove the Wasm dispatcher directly. Each request
created two single-brand objects. The counters subtract 10,000 from
40,000 requests on the fixed route and 1,000 from 4,000 requests on
both other routes. The driver checked response status and body length
on every iteration.

| Route | Allocation bytes per request | Instructions per request | Cycles per request |
| --- | ---: | ---: | ---: |
| Fixed | 7,472 → 7,312 | 81,035 → 80,283 | 26,042 → 25,303 |
| JSON | 14,184 → 14,024 | 189,990 → 188,792 | 58,015 → 56,850 |
| Catalog | 88,024 → 87,864 | 831,944 → 830,899 | 228,667 → 224,046 |

Allocation traffic and RSS moved differently. In seven additional warm
pairs, sampling Linux `smaps_rollup` every 4 ms gave these median peaks.

| Workload | Process RSS (KiB) | Anonymous RSS (KiB) |
| --- | ---: | ---: |
| One brand | 29,744 → 29,960 | 6,204 → 6,204 |
| Fixed | 46,132 → 48,548 | 14,996 → 15,000 |
| JSON | 52,904 → 45,776 | 14,876 → 14,856 |
| Catalog | 47,616 → 54,548 | 17,012 → 17,048 |

File-backed pages explain almost all the variation in process RSS.
Serialized native code shrank by one 4 KiB page in each workload.
The catalog's resident GC heap after 4,000 requests went from
7,274,496 to 7,294,976 bytes. These measurements support a reduction
in allocation traffic. They show no consistent resident memory saving.

The [promotion regression](../tests/js/private-brand-promotion.js)
exercises private-only objects, methods, both orders of weak and private
state, symbols, computed property names, spreading, frozen objects,
separate property maps, static fields, duplicate initialization and
forced garbage collection. A separate trial of a shorter private
environment search cost extra instructions in class-heavy workloads
and was dropped.
