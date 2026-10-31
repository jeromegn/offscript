# Quantized lazy-unit data placement

Native lazy batches embed absolute data/name addresses and use exact placement
and canonical-dependency guards. The host and guest share an arena: runtime
property names can therefore change a later batch's data base. In the recorded
16 KiB base workload, a generated `closure_listenable_` property name occupied
52 bytes in population and 48 in a later process. The next batch moved by four
bytes and correctly missed. Two later batches kept their own base but rejected
positive dependencies pointing into the moved batch. These three safe compiles
made that visit unsuitable as a pure learned-cache benchmark.

Lazy batch placement now aligns the arena cursor to 256 bytes before choosing
its cache key or preparing a compiler request. The same selected base flows
through cache capacity validation, compilation, retries and linking. Ordinary
arena allocations and guest runtime names keep their existing four-byte
alignment. Exact-address keys and positive/negative dependency checks are
unchanged; crossing an alignment boundary still causes a safe miss.

The helper uses an existing region only when the checked aligned cursor plus
the requested reserve fits. Otherwise it allocates a fresh region rounded from
that reserve to whole 64 KiB pages. A fresh page is already aligned, so adding
worst-case padding to its reserve would waste pages and is deliberately avoided.
Address/page arithmetic is checked before growth; growth failure leaves the
arena cursor and end unchanged. It never wraps an address or moves a cursor
backwards inside a live region.

For the failing prefix, a saved-artifact replay reproduced every earlier batch
placement before varying the generated name between zero and six suffix digits.
It applied the candidate policy to all earlier batches, not just the failing
address. Sixteen-byte alignment still produced two bases; 64/128/256 bytes each
produced one. At 256 bytes, explicit prefix padding was 616–628 bytes and the
modeled prefix memory size stayed 3.5 MiB. Four-KiB alignment raised it by
128 KiB, and whole-page alignment by 768 KiB. This establishes why modest
quantization is worth testing, not a universal stability guarantee.

A placement in an existing region wastes at most 252 bytes when its original
cursor was four-byte aligned (255 in general). An alignment-induced move to a
fresh region can also abandon a tail just under `reserve + 255` bytes; total
linear-memory overhead is therefore not bounded by batch count times 255.
Those pages are per store, so concurrent stores multiply the cost. No new
process-wide retained structures are introduced. Existing native cache bounds,
record lifetimes and closure healing are unchanged. Mapped bytes, committed
linear capacity and actual resident pages must be measured separately.

Focused tests cover exact fits, aligned no-fits, checked address limits, fresh
page rounding, failed growth without cursor mutation, and real native-cache
reuse across stores with deterministic variable-length guest property names.
The integrated regression also deliberately crosses a boundary: a changed first
base misses, and a second unit at the same base rejects its moved positive
string dependency. Repeated visits learn the new state; returning to the old
state still validates its dependencies. Optimized and unoptimized configurations
are covered. The final selected checks passed: 23 lazy library tests, 20
JavaScript variants across both compiler configurations, and 22 optimized
`Map.prototype.get` Test262 variants. An earlier Test262 run was discarded
because a concurrent build changed its CLI input; the final run used the stable
binary. Release performance and memory measurements remain pending.
