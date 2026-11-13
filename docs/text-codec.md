# TextEncoder and TextDecoder

The shared runtime implements the WHATWG TextEncoder and TextDecoder APIs in
the Wasm DSL in `vendor/jawsm/src/wasm.rs`. `src/text_codec.rs` installs their
late name data and selects inclusion. There is no encoding host import or
JavaScript wrapper for an embedder to ship. The normal runtime allocation,
collector and buffer-lifetime infrastructure still applies.

## API and compatibility

`new TextEncoder()` exposes `encoding === "utf-8"`. `encode(input = "")`
converts its argument to a string and returns a fresh Uint8Array whose length
is exactly the encoded byte count. Lone surrogates become U+FFFD. `encodeInto`
requires a primitive string and a genuine Uint8Array, including subclasses;
Uint8ClampedArray and other views throw TypeError. It never splits a scalar
value and returns an ordinary `{ read, written }` object in that property order.
Read counts UTF-16 units; written counts bytes. Detached destinations have zero
capacity, matching Node.

`new TextDecoder(label = "utf-8", options = {})` supports `fatal` and
`ignoreBOM`; its encoding, fatal and ignoreBOM getters check the receiver's
brand. Decode accepts ArrayBuffer, SharedArrayBuffer, all typed arrays and
DataView, respecting live byte offsets and extents after options conversion.
Detached and out-of-bounds inputs are treated as empty input, matching Node.
`{ stream: true }` preserves incomplete sequences. The decoder follows the
maximal-subpart replacement rule, strips one initial BOM unless ignoreBOM is
true, resets between non-streaming messages and throws TypeError in fatal mode.

Labels are ASCII case-insensitive, with leading/trailing ASCII whitespace
removed. UTF-8 labels: `unicode-1-1-utf-8`, `unicode11utf8`, `unicode20utf8`,
`utf-8`, `utf8`, `x-unicode20utf8`. UTF-16LE labels: `csunicode`,
`iso-10646-ucs-2`, `ucs-2`, `unicode`, `unicodefeff`, `utf-16`, `utf-16le`.
UTF-16LE also validates surrogates and supports streaming partial bytes/pairs.
Other labels use the optional factory below or throw RangeError.

Both constructor lengths are 0. Method lengths are encode=0, encodeInto=2,
decode=0; getter lengths are 0. Names, standard prototype relationships,
subclassing, Symbol.toStringTag, and writable/configurable global properties
are covered against Node 24.16.0. Methods and getters are enumerable and
configurable; methods are writable. Constructor prototype properties are
non-writable/non-enumerable/non-configurable. Name and length use the runtime's
existing lazy function metadata. Encoding values have a separate cache of exactly two immutable
strings, initialized only on the first getter call. Prototypes and method functions are installed
at startup like the existing small built-ins, accounting for the measured
small live-heap cost below.

The [Encoding Standard](https://encoding.spec.whatwg.org/) is authoritative.
Two Node 24.16.0 implementation details differ: Node can strip two consecutive
BOMs when the first is split after byte one or two and the final call is
non-streaming; this runtime strips only the first. Dictionary members are read
once here; Node reads constructor option getters more than once. Node-only
`Symbol(nodejs.util.inspect.custom)` methods and Node-specific error codes
are not provided.

## Inclusion and precompiled runtimes

`JavascriptOptions.text_codecs: bool` is the single build switch. It is true
by default, including with UNOPTIMIZED compiler passes. Script and Browser
variants include the codecs; Test262 omits them regardless of this option.
Closed strict-native TypeScript modules omit these unreachable JavaScript APIs.
Disabling the option removes the functions, codec types, globals, name data and
installation calls completely. The existing option bitset includes the new
bit, so runtime, unit, lazy-program and precompiled RuntimeTarget keys separate
both configurations.

For example, select the runtime configuration in a distribution target:

```rust
let target = ferroscript::RuntimeTarget {
    variant: ferroscript::units::Variant::Script,
    options: ferroscript::JavascriptOptions {
        text_codecs: false,
        ..Default::default()
    },
};
ferroscript::precompile_runtimes(&engine, output_directory, &[target])?;
```

The same field applies to whole-module compilation and custom targets through
Scripts.options. Use the same options with `units::runtime_preparation` when
loading and compiling against a custom precompiled runtime. The CLI uses the
default runtime configuration. No additional import is needed when enabled.

## Optional legacy factory

Install `JAWSM.textDecoderFallback = function (label, options) { ... }` in the
embedder's initialization script. This is consulted only for labels the native
codecs do not implement. The label is normalized; options is the original value.
Return null/undefined to decline (the constructor throws RangeError), or return
a private delegate with canonical `encoding`, boolean `fatal`/`ignoreBOM`, and
`decode(input, options)`.

The runtime snapshots these metadata properties, retains the delegate only
through its owning decoder, and returns a branded TextDecoder instance with
the requested prototype. Decode forwards the original arguments and calls the
delegate with itself as `this`. The delegate owns legacy options validation,
BufferSource handling, decoding and streaming state; exceptions propagate.
Changing/removing the factory affects new instances only. There is no registry
retaining completed instances. UTF-8 and UTF-16LE never look up the factory.

An embedder may instead assign/define its own TextEncoder and TextDecoder on
globalThis; the built-in globals are writable and configurable.

## Runtime work and memory

Encoding flattens a rope once; a zero-capacity destination does not flatten
or inspect its source. Conservative ASCII flags on Latin-1 slices are
discovered by a block scan and cached in the immutable string's header. The ASCII flag permits a single GC array.copy,
a direct GC-to-linear byte loop, or one external-memory accessor call. The
separate sizing pass allocates nothing and does no destination work. The
writer computes only the bytes for the current scalar's width. encodeInto
writes directly into ordinary GC/linear storage. External non-ASCII and shared
destinations use a temporary bounded by destination capacity and the source's
maximum encoded length, then one bulk commit. External ASCII writes need no
intermediate buffer.

Decoding scans ASCII in blocks, then copies into a one-byte string. Complete
valid sequences use a scalar fast path, with the exact state machine as a
fallback for invalid or incomplete input. No per-character concatenation or
host/helper crossing occurs in the codec loops. External/shared input is
snapshotted once per view. Wide GC storage is snapshotted only for the requested
range, without materializing the entire backing buffer.

Empty flushes with no pending sequence allocate no scratch array. Constructors use the existing
intrinsic-identity cache and an own-receiver flag, avoiding a throwaway
receiver and duplicate prototype lookup without adding a branch to ordinary
application construction.

State retains only scalar counters, flags, at most one UTF-16 byte/surrogate,
and an optional delegate. It never retains previous input buffers. There are
no input caches or persistent growing scratch pools. For valid non-ASCII UTF-8,
the scratch UTF-16 array occupies twice the input byte count; output using less
than 75% of it is copied to an exact array. Invalid-input fallback can discard a
speculative fast-path scratch array and allocate byte/wide scratch arrays;
all are bounded by the current input. ASCII output has exact byte storage.

The remaining large-input costs are scalar GC-array accesses, UTF-8 validation,
and linear-memory/GC copying. Mixed decode still uses about seven times Node's
instructions. A bulk GC-array/linear-memory transfer primitive is a worthwhile
follow-up to prototype: the measured ASCII copy floors are about 11 instructions
per unit for encoding and 18 for decoding. This broader runtime/compiler change
has not been implemented; no speed claim relies on it.

## Measurements

Test262-profile CLI, built only with `scripts/agent-cargo.sh build --bin
ferroscript`, and the specified Node 24.16.0 binary. CPU 16 on the shared
Ryzen 9 7950X; all benchmarks were inside MemoryMax=8G scopes. Instruction
counts are user-space perf counts for N operations minus the same program
with zero operations, divided by N × source UTF-16 length. The mixed pattern
is `Aé中😀`, padded with ASCII to the requested UTF-16 length; decode input
is its UTF-8 encoding. Native means ordinary JavaScript `run`; interpreter
means `FERROSCRIPT_TIER_THRESHOLD=inf run --tiered`. Built-in kernels remain
native in both. Elapsed loops use Date.now at millisecond resolution, amortized
over many iterations. Each cell is **instructions/unit ; ns/unit**, using median
instructions and the best elapsed-loop time of three repetitions.

The one-minute load average ranged from 14.79 to 17.45. Times remain
load-sensitive. Raw counts and per-row load averages are in
[measurements.json](text-codec/measurements.json).

| Operation | Input | UTF-16 units | Native | Interpreter | Node |
|---|---|---:|---:|---:|---:|
| encode | ascii | 16 | 83.62 ; 4.062 | 172.71 ; 7.812 | 251.17 ; 12.500 |
| encodeInto | ascii | 16 | 113.36 ; 5.312 | 215.00 ; 13.750 | 57.36 ; 4.062 |
| decode | ascii | 16 | 93.72 ; 5.938 | 191.49 ; 8.438 | 91.20 ; 4.688 |
| encode | mixed | 16 | 160.37 ; 6.562 | 249.47 ; 10.000 | 287.80 ; 13.125 |
| encodeInto | mixed | 16 | 167.49 ; 7.188 | 269.12 ; 11.250 | 81.83 ; 3.750 |
| decode | mixed | 16 | 167.74 ; 7.188 | 265.51 ; 11.562 | 192.89 ; 8.438 |
| encode | ascii | 1,024 | 1.55 ; 0.119 | 2.94 ; 0.179 | 21.26 ; 0.983 |
| encodeInto | ascii | 1,024 | 1.90 ; 0.119 | 3.49 ; 0.209 | 12.09 ; 0.507 |
| decode | ascii | 1,024 | 8.97 ; 0.387 | 10.50 ; 0.447 | 3.44 ; 0.238 |
| encode | mixed | 1,024 | 79.88 ; 2.891 | 81.28 ; 2.950 | 56.45 ; 2.116 |
| encodeInto | mixed | 1,024 | 59.54 ; 2.116 | 61.13 ; 2.205 | 36.31 ; 1.192 |
| decode | mixed | 1,024 | 69.36 ; 2.623 | 70.91 ; 2.712 | 13.14 ; 1.013 |
| encode | ascii | 1,048,576 | 11.10 ; 0.775 | 11.11 ; 0.775 | 16.69 ; 0.983 |
| encodeInto | ascii | 1,048,576 | 11.00 ; 0.387 | 11.00 ; 0.373 | 10.98 ; 0.373 |
| decode | ascii | 1,048,576 | 17.90 ; 0.775 | 18.00 ; 0.790 | 0.63 ; 0.462 |
| encode | mixed | 1,048,576 | 70.99 ; 3.934 | 70.99 ; 3.368 | 51.90 ; 2.325 |
| encodeInto | mixed | 1,048,576 | 50.20 ; 1.818 | 50.20 ; 1.803 | 35.38 ; 1.162 |
| decode | mixed | 1,048,576 | 60.76 ; 2.757 | 60.28 ; 2.757 | 8.68 ; 1.550 |

The first encoder version measured about 109/64 instructions per unit on
large mixed encode/encodeInto; separate counting and width-specific writes
reduced those to about 71/50. General streaming decode initially measured
about 160; validated width-specific decoding reduced it to about 61. Decoder
instruction counts remain above Node, despite roughly comparable-order
latency. No claim of Node-equivalent decoder instruction efficiency is made.

## Cost of inclusion

The 5524de05 baseline binary was built first and retained. The final branch
includes the requested origin/main merge (1eaa80ae). To isolate this feature
from that merge, the same final source was also built with text_codecs false
and true. Native sizes are the page-padded `.text` section of Wasmtime's
serialized runtime under the exact CLI configuration, including module-wide
inlining. Serialized artifact size includes metadata and read-only data too.

| Runtime artifact | 5524de05 | Final, disabled | Final, enabled | Inclusion delta |
|---|---:|---:|---:|---:|
| Runtime Wasm bytes | 1,707,650 | 1,707,841 | 1,721,065 | +13,224 |
| Runtime native text bytes | 8,269,824 | 8,269,824 | 8,335,360 | +65,536 |
| Serialized native artifact bytes | 12,223,632 | 12,223,880 | 12,321,888 | +98,008 |

Warm visits to `/data/ferro-agents/shared-bench/page.js`, `run --tiered`,
three alternating repetitions after cache warm-up, without diagnostic logging
in the counted process:

| Counter | 5524de05 median | Final median | Change |
|---|---:|---:|---:|
| User instructions | 155,431,930 | 155,636,103 | +204,173 (+0.131%) |
| Page faults | 4,018 | 4,004 | -14 |
| Minor faults | 4,018 | 4,004 | -14 |
| Major faults | 0 | 0 | +0 |

Load average during these visits: 16.81–16.81. Fault counts vary with
page residency. The native code increase is exactly 64 KiB, and the page
instruction increase is below 0.3%, so Script/Browser remain enabled by default.

GC heap immediately after an empty script startup, without touching either
codec, then after an explicit collection of that same store:

| GC heap bytes | Disabled | Enabled | Inclusion delta |
|---|---:|---:|---:|
| Allocated before collection | 484,088 | 486,432 | +2,344 |
| Live after collection | 366,056 | 368,040 | +1,984 |

These are guest GC bytes, separate from native code, host allocator metadata
and temporary compilation memory. The page's diagnostic heap report rounds
to 0.01 MiB: 16 MiB capacity, about 3.82 MiB resident, 3.81/3.82 MiB allocated
for baseline/final. Large encoded arrays use the existing linear-buffer
allocator, which collects after 64 MiB of allocation pressure before growing
again; their pages follow its existing sentinel reclamation/discard rules.
The scalar kernels add no persistent input buffer roots or queues.

The compiler executable itself also contains the Rust DSL generator; runtime
inclusion does not remove that compiler implementation. Its `.text` is 57,631,312 → 58,183,280
bytes (+551,968, including upstream merge changes); this is independent of
the runtime inclusion option and distinct from distributed runtime `.text`.

## Validation and reproduction

Expected stdout for all new JavaScript files was generated by
`/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node`.
The encoder/decoder regressions cover descriptors and brands, coercions,
surrogates, every destination capacity for mixed text, large payloads,
literals/concatenations/slices/fromCharCode, all single-byte decode values,
invalid-sequence tables, every streaming split, randomized invalid streaming
splits, BOM/fatal recovery, offset/detached/resized views and wide storage.
Separate regressions cover the legacy factory and genuine external memory
(the library fixture runs the same JS file against its external buffer).

- Full JavaScript suite: 1,516 cases passed in default and unoptimized modes.
- Library suite: 510 passed, 24 ignored; includes external-memory checks.
- CLI suite: 21 passed after the compact native-TypeScript startup fix.
- Final codec selection: 8 passed in default and unoptimized modes after the
  final localized empty-flush/fatal-BOM corrections.
- Final four codec scripts: all passed in native, threshold-2 tiered and
  interpreter-only modes (12 checks).
- Inclusion test: disabled globals absent; Test262 helper definitions absent;
  on/off runtime artifacts and idle heap measured from the same source.
- `scripts/agents.py check --path .`: passed. No Test262 was run.

Full suites ran in foreground MemoryMax=24G/MemorySwapMax=0 scopes with timeouts
and logs. Compressed logs are in [text-codec/](text-codec/). Benchmarks use
`benchmarks/text-codec/measure.py` and `presence.py`, inside 8G scopes. To
reproduce isolated artifacts/heap: set FERROSCRIPT_CODEC_COST_DIR and run
`scripts/agent-cargo.sh test --lib -- text_codec::tests::inclusion_and_layout --nocapture`.
That probe explicitly restores CLI inlining, which library tests normally omit.

Not implemented: legacy encoding tables, native UTF-16BE, TextEncoderStream or
TextDecoderStream, Node-only inspection/error-code extensions, and a bulk
GC-array/linear-memory transfer primitive. Legacy support belongs in the
optional delegate. Decoder instruction efficiency remains the measured
performance gap described above.
