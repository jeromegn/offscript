# Resolved module reads and private counters

The linked compiler can avoid resolving a name through a chain of scopes on
every use. Each module record owns a Wasm instance, even when two records
share compiled code. The existing module constant cache keeps one nullable
reference per selected binding in that instance. The environment remains
authoritative, so the collector can clear those references.

## Which reads qualify

OXC identifies the binding of an identifier before the compiler wraps the
module in a generator. Two helper names carry the distinction between a local
binding and an import through scope analysis. Both are ordinary variable reads
if the site pass is disabled. This lets a function capture a stable binding
even if another function has a parameter of the same name. A direct eval in
the module disables these proofs.

A local binding must have no redeclaration or write after initialization.
Classes and potentially repeated var initializers use the general path. A
direct top-level var can also be declared without an initializer, then assigned
once in a top-level expression statement or sequence. Reads in a cycle can
observe undefined before that assignment. Undefined is the cache miss marker
in a linked unit, so a later read still resolves the binding. A read in the
temporal dead zone still throws.

## Imports

A third field in a local export record marks a stable binding. Resolution
forwards that fact through named and star re-exports. Native operation 10
installs the ordinary read-only import and adds a bit to its boxed binding
metadata. The import's lookup cell receives a copy of that bit when the
runtime resolves the binding. The existing cell has 15 bits of depth and
16 bits of slot index. The sign bit carries the proof except at maximum
depth, where marking is disabled to keep the global lookup sentinel of -1
distinct. This adds no cells or per-import heap objects.

A successful import read can fill the value cache only with this proof.
Mutable exports, synthetic bindings and unmarked module records keep live
reads. Mutating the fields of an exported object still affects every reader.

## Promoted functions

Reparsing a function in isolation gives its references new OXC IDs. The
compiler matches identifier byte offsets against the original module, so
a nested parameter can shadow a cached binding. It only does this when the
wrapper preserves the original body bytes at the expected offset. The same
mapping carries hints for aliases such as `const check = Array.isArray`.
The generated call still checks the current callee.

The 64-entry source cache keeps at most 8,192 read offsets and 512 alias
sites per module. Larger read sets fall back to the existing name analysis.
The cache holds no JavaScript values.

## Private counters

An eager linked module can keep a private uninitialized var in an f64 global
when every resolved use is a numeric literal reset or a prefix or postfix
update. The global starts at NaN, the result of numeric conversion of
undefined. Only a consumed update result needs a JavaScript value. An
ordinary read, export, redeclaration, unknown write, direct eval, deferred
body or live Tier 2 keeps the normal binding operations.

## Measurements

A controlled probe toggled all three changes in one binary. The linked
Catalog workload ran on CPU 5 with separate warmed caches, taking the median
of nine alternating pairs. Per-render work is the change from 1,000 to 4,000
renders, or 125 to 500 for 96 products. Hardware counters are user mode only.

| Products | Instructions before | Instructions after | Reduction | Cycles before | Cycles after | GC bytes in both |
|---:|---:|---:|---:|---:|---:|---:|
| 4 | 354,271 | 316,536 | 10.7% | 97,777 | 87,975 | 26,801 |
| 12 | 945,844 | 846,373 | 10.5% | 266,017 | 234,767 | 71,931 |
| 96 | 7,223,607 | 6,475,939 | 10.4% | 1,977,779 | 1,856,854 | 545,647 |

The retained build measured 846,374 instructions per 12-product render.
Its three script units grew from 320,776 to 324,007 Wasm bytes and from
1,021,928 to 1,051,944 native cache bytes against the probe baseline.
The shared runtime is excluded. Resident GC pages after 4,000 renders
were 5.418 and 5.414 MiB in the two runs. In five runs with the runtime
cached and the script units cold, median Wasmtime compilation of the three
units rose from 538 to 552 ms. Median peak RSS during that workload was
100 MiB in both cases.

A loop comparing an imported value to a local four times per iteration
illustrates the tradeoff. Instructions per comparison including loop work fell
from 178 to 45 on a stable export and rose from 178 to 188 on a mutable export.
The latter still takes the original lookup and now also checks cache eligibility.

The module graph fixtures cover cyclic initialization, live imports, shadowing,
counter updates and direct eval. A separate 2 MiB heap run exercised the
cyclic graph across eight full collections and one minor collection with
962,560 resident GC bytes in both builds.
