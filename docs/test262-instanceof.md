# `instanceof` and `Symbol.hasInstance`

The `instanceof` operator now observes `Symbol.hasInstance`, calls custom
methods with the right receiver, propagates abrupt completions and throws for
invalid methods or right-hand sides. The built-in method performs ordinary
prototype checks, validates the prototype, and delegates bound functions to
their targets. The intrinsic method has the standard property descriptor.

In a matched selection of 16 Test262 files (32 variants), passes increased
from 10 to 32 with no status regressions. The focused Rust regression and
constructor guard test also passed on the candidate before integration. Proxy
traps and callable Proxy objects remain unsupported independently.
The combined build passed the focused `instanceof`, function prototype
descriptor and constructor guard tests.
Its fixed 559-variant sample passed 443 variants, with every status matching
the preceding async-integrated baseline. The sampled `instanceof` failure
requires the separately unsupported dynamic `Function` constructor.

Every operator performs the observable symbol lookup. When the resolved
method is the unchanged built-in, it takes the ordinary check directly without
allocating a temporary argument vector or creating a generic call frame;
custom methods use the general call path. The runtime keeps one additional
reference to the intrinsic method. Runtime memory, throughput and generated
Wasm size were not measured.
