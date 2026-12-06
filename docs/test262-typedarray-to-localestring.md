# TypedArray.prototype.toLocaleString

The shared TypedArray prototype now provides `toLocaleString`. It validates
the receiver and captures the length once, then reads each element live and
calls its current `toLocaleString` method with the original locales and options.
This preserves observable calls and supports buffer resize or detachment during
iteration. Result strings are retained in a temporary reference array and
assembled into one checked-size output using bulk copies; references are cleared
as they are copied. The final string uses Offscript's four-byte-per-code-unit
representation. Peak live or retained memory was not separately measured.

The focused regression passed. A matched selection of 40 pinned core and
Intl402 files improved from 12/80 to 74/80 passing variants, with no regressions.
The remaining six official failures are three resizable-buffer tests whose
harness dynamically constructs subclass constructors using `Function`, which
Offscript does not support. Separate diagnostic copies that omitted only those
unavailable subclass entries passed for the native constructors; these copies
are not counted as Test262 passes. The fixed core and Annex B sample remained
at 462/559 passes, with no status changes. It is a regression check, not an
overall ECMAScript coverage rate.

A Offscript-only guest-timed probe used precompiled Wasm, warmup and alternating
measured pairs. An existing 65,536-element typed-array set/get workload had
matching checksums and measured 140–141 ms both before and after. Candidate-only
`toLocaleString` on 32,768 elements measured 59–60 ms, with stable output; a
256-element case was at the millisecond clock's resolution. The matching
existing-operation Wasm module grew by 1,287 bytes. Process RSS included the
runtime and Wasmtime and was not a measurement of the method's live allocations.
