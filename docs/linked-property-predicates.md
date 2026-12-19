# Property tests in linked code

Repeated conditions can spend more time entering a helper, classifying
the receiver and probing its property site than evaluating the condition.
The default script compiler recognizes three cases around compact own
data reads.

- Adjacent tests on one receiver, such as `if (o.before) ...` followed
  by `if (o.after) ...`, can share one layout check. Every field must
  have an exact primary slot and hold `undefined`. A single miss resumes
  before the first test. The first arm can change the second property.
- In `if (o.start) o.start(x)`, the compiler can reuse the value of an
  own data slot as the method. The ordinary truth test, method receiver
  and argument order stay intact. On a miss the test and the method
  each read the property, so a getter can return two different values.
- In `o != null && o.field` or `if (o) return o.field`, a successful
  slot probe proves that the receiver passed the condition. The first
  read of the true arm can use the saved field value, even when that
  value itself is falsy.

Each probe checks a plain compact object and compares its current shape
with the primary word in the read site before touching the values array.
Inherited properties and accessors have different encodings. The runtime
still handles getters, proxies, missing slots and other representations.
No user code runs before a fallback.

For a cached module binding, the compiler can also use the existing
[watched absence check](compact-property-guards.md) directly. It checks
the current object, key filter, watch epoch and first prototype identity.
Relocatable units use the linked name and site addresses. A null cache,
including one cleared by GC, takes the original lookup. Live binding reads
without a value cache stay intact.

Large linked functions also get a shortcut for locals that occur in a
string test. Each use checks the current value again. Both static and
dynamic strings use their length for truthiness, `undefined` is false,
and every other value goes through the original conversion.

## Limits

A unit gets up to 32 callback sites or groups, 24 receiver conditions
and 24 module predicates. One instruction list can expand at most eight
sites, with up to six tests per group. The property paths share two
reference locals and two integers per function, including any existing
compact read temporaries. There is no new cache, heap allocation or
long-lived root. String shortcuts require at least 1,200 instructions and
are limited to 16 candidate locals per function and 64 sites per unit.

## Measurements

The linked CatalogPage comparison used the same probe build with these
transformations enabled or disabled. Each row shows medians of nine
alternating pairs on CPU 5 with separate warm caches. Per-render counts
use the difference between 4,000 and 1,000 renders or between 500 and
125 renders for 96 products. Every invocation checked output length.

| Products | User instructions before | After | Reduction | User cycles before | After |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 316,457 | 303,732 | 4.02% | 89,413 | 86,961 |
| 12 | 846,139 | 811,027 | 4.15% | 240,313 | 237,548 |
| 96 | 6,474,086 | 6,203,922 | 4.17% | 1,865,430 | 1,769,548 |

The host was busy. Individual cycle measurements favored both builds.
For 12 products, GC traffic held at 71,931 bytes per render and the
resident GC heap at 5,677,056 bytes after 4,000 renders. Median warm
process peak RSS was 49 and 44 MiB, respectively, including mapped
code. In a separate nine-pair run with cached runtime and fresh script
units, median CPU time for late cleanup rose from 7.8 to 8.3 ms. Total
CPU time for loading the modules and rendering once was 650 and 644 ms.

The three script units grew from 324,325 to 327,692 Wasm bytes and from
1,052,328 to 1,060,504 serialized native bytes. A separate build with the
probes removed reused a flag in place of one temporary reference. It
produced 327,636 Wasm bytes and measured 811,963 instructions per render
at 12 products. For a separate callback loop the probe reduced instructions
by 12% with undefined hooks and 11% with an active hook. A module check
with an installed callback cost 2% more, since the absence guard fails
and falls back.

The `guarded-property-predicates` fixture covers descriptor changes,
prototype mutation, receiver identity, exceptions and read order. Pages
with 4, 12 and 96 products matched the baseline byte for byte with regular
and escaped titles. Direct CLI checks with a 2 MiB heap also covered
cyclic imports, direct eval and reassignment of a local between a string
test and a truth test. Both VM
link modes installed a live Tier 2 specialization and returned the expected
results after shape, getter, callee and prototype changes.
