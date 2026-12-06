# Array.prototype.includes

Offscript now uses a native `Array.prototype.includes` implementation and retains
the vendored JavaScript implementation as a fallback. The fallback is a strict,
named method with the standard property attributes. The native method performs
length and `fromIndex` conversion in specification order, compares using
SameValueZero, and reads holes, inherited properties, Proxies, typed arrays, and
resizable views through the appropriate indexed Get path. Ordinary dense array
entries use a direct slot read; holes only bypass property lookup while the
indexed prototype chain is known clean.

The focused regression passed, covering descriptors, receiver errors, length and
index coercion, sparse arrays, Proxy access order, large indices, typed arrays,
and resize during `fromIndex` coercion. In the matched pinned Test262 includes
cohort, passes improved from 48/60 to 54/60, with no status regressions. The six
remaining runtime failures are resizable-buffer variants whose helper attempts
to create subclasses using the currently unsupported dynamic Function
constructor. This is a likely harness limitation, not a confirmed includes
failure. The fixed core and Annex B sample remained 462/559 passes with zero status changes;
that stratified sample is a regression check, not overall conformance.

A Offscript-only probe compared six matching dense, sparse, and generic arraylike
workloads after precompiling both versions. Checksums matched. Candidate/baseline
median process-wall ratios ranged from 0.959 to 0.992 in three pairs, but each
run included roughly 2.5 seconds or more of process startup, Wasmtime loading,
and initialization, so these results do not establish a steady-state speedup.
The Proxy workload was excluded from matched timing because the old implementation
failed its checksum. Each tested Wasm artifact grew by 1,595 bytes. The generic
path still formats each visited index as a string and performs general property
lookup; dense ordinary arrays avoid that per-element work.
