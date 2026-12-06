# Browser Trusted Types boundary

`Variant::Browser` installs native Trusted Types support in
`src/browser/trusted_types.rs`. CLI and Test262 programs and standalone
artifacts of custom targets (`offscript::target`, such as Bowser's app target)
do not install these hooks.

The embedder's trusted bootstrap must capture the configurable `__offscriptTT*`
capabilities, install the eval/Function check callbacks once, then remove the
capabilities before author code. Bowser does this in
`assets/js/offscript-trusted-types.js`, alongside its shared Trusted Types factory.

Brands are immutable WasmGC records inside an object's internal value slot,
authenticated with a per-store reference. JavaScript prototypes and properties
cannot create or copy a record. DOM authorization remains host-side, with exact
serialized-request checks and bounded staging; authorization and the following
host call execute together in native Wasm without calling JavaScript.

Eval hooks precede direct-eval context registration to preserve lexical scope
when a default-policy callback reenters eval. All four function constructors
check their original arguments before coercion loses trusted-value identity.
The constructors retain their internal argument/source adapter natively.
Bootstrap removes `dynamic_compile`, `dynamic_function`, `scoped_function`,
`module_compile` and the compiler-returning `module_set_compile`
from the runtime's `__es` object, whose binding can otherwise be reached through
an identifier even though it is not a property of `globalThis`. The retained
adapter closes over the raw compiler; scripts cannot obtain that capability by
replacing the public properties. Module loading is separately denied by the
browser host.

The embedder updates `page_set_eval_allowed` from CSP; TrustedScript acceptance
does not waive that gate. Tests in Bowser's `src/page_offscript_tests.rs` use
the actual compiled runtime and native host authorization under eager and lazy
page units, including raw compiler-capability removal and tampered adapters.

Records live in the store's GC heap. A single grow-on-demand scratch buffer per
store encodes text and receives pending-script packets, with a maximum of
128 MiB plus 65,541 bytes. It retains capacity until store destruction, retains
no host pointers to GC strings, and is allocated only when the large-text or
pending-script path is used. DOM HTML staging has the browser's separate 1 MiB
limit. UTF-8 byte counting runs natively rather than calling JavaScript once per
code unit. Ordinary protected writes still pay for host classification before
and after policy conversion; changing that boundary needs equivalent reentry
and authorization checks.
