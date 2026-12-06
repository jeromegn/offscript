# Iterator.prototype.every

`Iterator.prototype.every` uses the existing shared iterator prototype. It
validates the receiver and callback, caches `next`, invokes the callback with
the yielded value and index, and closes the iterator when the callback throws
or returns a falsey value. Getter and close errors follow their respective
abrupt-completion precedence. The `Iterator` abstract constructor and its
prototype accessors are installed on the same intrinsic used by existing
built-in iterator families.

The matched pinned selection of `Iterator` constructor and `every` tests
changed from 2/80 to 76/80 passes. The four remaining variants fail in the
compiler with the same `unknown label: $loop-1` error on both binaries; they
are not counted as helper passes. The two baseline passes expected a
TypeError and could pass even with the method absent. Reports:
`/data/offscript-test262-iterator-every-baseline` and
`/data/offscript-test262-iterator-every-candidate`.
When tested separately on the combined implementation after the yield-star
continuation fix, those four variants all passed; the matched four-case
baseline had four compiler failures. Reports:
`/data/offscript-every-baseline-compiler-cases` and
`/data/offscript-every-combined-compiler-cases`. The full 80-variant selection was
not rerun on the combined binary.
The combined fixed 559-variant stratified sample improved from 437 to 439
passes: only the two `every/prop-desc.js` variants changed status. This is not
an overall conformance rate. Report:
`/data/offscript-every-integrated-sample-559`.

The implementation caches the shared intrinsic at runtime initialization,
which replaces the earlier equivalent temporary Array iterator lookup in the
collection initializer. It invokes callbacks directly where the scalar call
ABI applies and does not create a per-element iterator wrapper. The helper
does create its shared constructor/method/accessor functions at startup; live
memory, retained capacity and application RSS have not been measured. The
counter currently uses JavaScript Number increments; iteration counts beyond
2^53 cannot exactly model every mathematical counter-to-Number conversion.

For an equivalent ordinary-iterator probe, generated Wasm grew from 1,092,033
to 1,105,808 bytes (+13,775 bytes). Five end-to-end CLI timings ranged from
2.21–2.34 seconds before and 2.24–2.33 seconds after; a concurrent compilation
made these results noisy, and they include Wasmtime compilation and process
startup. They do not establish a runtime performance or memory change.

Class constructors reject ordinary calls through the general class call guard.
The previously ignored regression for a class callback now passes and checks
that the iterator is closed when that call throws.
