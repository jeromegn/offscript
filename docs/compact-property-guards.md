# Guarding repeated operations on compact objects

## Building a fresh copy in its final layout

A [guarded for-in copy](guarded-for-in-copies.md) sometimes has a named
assignment immediately after the loop.

```js
var dst = {}, k
for (k in src) dst[k] = src[k]
dst.extra = value
```

When local lowering leaves the declaration, loop and assignment adjacent,
the compiler can skip creating an empty object and then extending the copy.
The guards require an independent local or constant value. An optional
condition can test a local or the number of arguments when the arguments
object has never materialized. A ternary can specialize on one safe arm.
The pass leaves all other outcomes to the original code. The loop binding,
extracted fields and destination are excluded as operands because the loop
can change them.

The helper accepts a nullish source or a matching copy proof that transfers
all the fields or extracts all of them. A negative key filter excludes
overwriting an existing slot. The assignment site's prototype check excludes
an inherited setter or non-writable property. The final shape transition
must already exist with default attributes. On success a private values
array is populated once and used to create the object. The loop's final key
and extracted locals remain observable. On a miss execution resumes at the
empty literal before any user code has run. The ordinary copy and assignment
train the caches. At most eight sites per module can use this path. No
additional proof table or long-lived object reference is needed.

## Module predicates and named assignments

For a predicate such as `if (config.callback != null)`, whole-program
compilation can reuse the module binding's cached value and the property
site's negative lookup. This requires an ordinary compact object whose
current key filter excludes the name, along with an intact watched prototype
chain. A cache sentinel, a possible own property or a prototype change
runs the original module and property reads. A missing field directly yields
the result of a nullish, truthiness or function test.

When a local receiver also supplies multiple named reads, a named assignment
can check its primary writable slot inline. The receiver is the one saved
before evaluating the right-hand side. The shape is checked after evaluation.
All other cases take the ordinary setter at the original site. Together these
new guards add up to two sites per function and 64 per bundle. A separate
budget keeps them from displacing groups of reads, which retain their
eight-site function and 192-site module limits. A copy loop has its own
budget and remains eligible after earlier functions use the last read site.

## Measurement

The isolated comparison used the same compiled renderer and runtime for
both sides. In a second copy of the Wasm the three guards were replaced
with their original fallback sequences, including the ordinary guarded
copy. Both copies were round-tripped through WAT. Samples use the warmed
4,000 minus 1,000 render delta after initialization. Each row gives the
median per render from 11 alternating pairs pinned to CPU 4.

| Products | Instructions before | Instructions after | Cycles before | Cycles after | GC bytes before | GC bytes after |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 287,450 | 275,882 | 74,999 | 70,627 | 26,984 | 26,856 |
| 12 | 769,268 | 736,133 | 195,053 | 188,056 | 72,368 | 71,984 |
| 96 | 5,887,008 | 5,628,118 | 1,542,131 | 1,447,894 | 548,752 | 545,680 |

Counters on a separate instrumented copy showed 98 successes in 99
attempts at direct construction per 12-product render. Empty literal
constructions fell from 139 to 41, ordinary named setter calls from 264
to 28, and named property reads from 420 to 281. The module absence
predicate hit 139 times. The primary writable slot guard hit 138 times.

The instruction reduction was 4.0–4.4%. Cycle counts varied with other
host activity. For 12 products after 4,000 renders, Wasm GC resident bytes
fell from 5,693,440 to 5,652,480, with 68 minor collections instead of 69.
Median warm peak RSS was 46 MiB before and 43 MiB after across five pairs.
Process RSS includes mapped code and varied between runs.

Removing the guards and the new helper from a stripped Wasm copy gives
an estimated cost of 2,554 bytes for the renderer, 3,298 bytes for the
script bundle, 3,295 bytes for the HTTP bundle and zero for the minimal
example. All three transformations appeared in the generated script and
HTTP bundles. Both link modes returned byte-identical HTML for 4, 12 and
96 products and for an escaped title.

The `fresh-copy-append`, `compact-property-guards` and `whole-module-sites`
fixtures exercise argument materialization, extraction order, aliasing,
accessors, prototypes, proxies, live mutations and uninitialized bindings.
