# Arguments callee and ThrowTypeError

Simple sloppy functions expose the executing function as the writable,
configurable `arguments.callee` data property. Strict functions and functions
with non-simple parameters expose the same realm-wide non-configurable
throwing accessor. That intrinsic is also used by the restricted
`Function.prototype` accessors and has frozen name/length metadata.

The focused selection improved from 0/35 to 33/35 passing variants; both
remaining variants require the unsupported cross-realm test harness. The fixed
559-variant sample improved from 421 to 423 passes: the previously exposed
missing strict arguments descriptors now pass. Sloppy arguments index/parameter
aliasing is a separate, still unimplemented behavior.

An alternating probe of 300,000 indirect JavaScript calls per sample yielded
medians around 221–228 ms before and 223–227 ms after, with other work running;
this is not a general throughput estimate. The probe's generated Wasm grew
from 1,060,579 to 1,061,967 bytes. Every JavaScript call now saves and restores
the active-function root, and each arguments object has a function reference
and mapping-status field. Strict and non-simple objects do not retain their
callee function. The actual per-object GC layout and application RSS impact
have not been measured; the call benchmark excludes compilation.
