# ErrorData branding

`Error.isError` and `Object.prototype.toString` recognize errors by an internal
brand rather than their prototype. Error constructors and runtime-created
errors store one private shared marker in the existing `Object.value` slot;
ordinary objects do not acquire another field or allocation. Wrapper and
other built-ins that inspect this slot check their own value types or markers.
The marker adds one shared object per runtime instance. An Error retains one
reference to it; ordinary objects pay no added per-object memory cost.

On the pinned `built-ins/Error/isError` selection, an exact 24-variant
comparison changed 18 runtime failures to passes; four harness-blocked and two
unsupported-compiler variants were unchanged. Two selected
`Object.prototype.toString.call-error` variants also changed from runtime
failure to pass. Proxy behavior remains unsupported and cross-realm tests are
harness-blocked. On current main plus this change, the fixed 559-variant
sample improved from 427 to 429 passes: the two `Error.isError/symbols.js`
variants passed and all other statuses were unchanged. This is a stratified
sample, not an overall conformance rate. The exact reports are
`/data/offscript-error-iserror-directory-before-6d`,
`/data/offscript-error-iserror-after-final-only`,
`/data/offscript-object-tostring-before-6d`, and
`/data/offscript-error-iserror-final-candidate`, and
`/data/offscript-error-integrated-sample-559`.

In a guest-timed probe of 250,000 `Object.prototype.toString` calls on ordinary
objects, seven runs had median 158 ms before and 157 ms after; the baseline
range was 154–209 ms, so this is not evidence of a speedup. The new
`Error.isError` call on ordinary objects had a 107 ms median over seven
250,000-call runs. These timings exclude compilation and are not general
application benchmarks. The change adds a brand check on the object
`toString` path; application RSS was not measured. Matched Test262 Wasm
modules for `symbols.js` increased by 636 bytes per strict or sloppy variant
(approximately 1.11 MB each); this is not the size of the engine executable.
