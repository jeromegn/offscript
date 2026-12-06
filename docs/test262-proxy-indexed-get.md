# Proxy indexed reads in arraylike operations

`TypedArray.prototype.set`, `Function.prototype.apply`, and other arraylike
operations use a shared indexed-read path. It now invokes Proxy `get` traps
on the source or its prototype chain with the original receiver. Dense arrays
still use their existing direct-element path. For larger indices the Proxy path
reuses the already formatted key instead of converting it a second time.

## Correctness

The focused `typedarray_set` test passed, including direct, inherited, and
nested Proxies, receiver identity, a resizable buffer grown by a trap, index
32 in `apply`, and Proxy-backed `Reflect.construct`.

A matched local run of four pinned Test262 files had the same outcome before
and after: four Proxy variants passed and four resizable-buffer variants
failed. The latter tests use helper-generated subclasses that are not available
in Offscript. In separate diagnostic copies filtering those unavailable constructors,
the old build missed the growth-triggering Proxy trap and failed on Uint8Array;
the new build passed both diagnostic files for all 11 available built-in typed
array constructors. These modified diagnostics are not counted as Test262 passes.

The fixed core and Annex B sample remained 462/559 passes, with no status
changes across the 559 matched variants. This is a stratified regression sample,
not a measure of overall ECMAScript conformance.

## Runtime observation

A Offscript-only execution probe compiled each version separately and measured
2,500 `apply` calls in the guest, alternating three runs. The dense-array
case measured 2–3 ms in both builds, too close to the timer's resolution for
comparison. The ordinary 64-index arraylike case measured 16/16/17 ms before
and 16/16/15 ms after, with matching checksums. This small probe did not reveal
a material regression; it is not a general performance benchmark.

The new Proxy behavior cannot be compared as an equivalent timing with the old
build, which did not perform the indexed Gets. On the candidate, 2,500 calls
with 8 indexed Gets each took 12/12/12 ms, and calls with 64 indexed Gets each
took 98/99/99 ms. Checksums, trap counts, keys and receiver identity passed.
The compiled probe grew from 1,244,425 to 1,244,569 bytes (+144 bytes).
Proxy indexed keys still need materialization, and ordinary prototype-chain
reads add a Proxy-record check per visited object.
