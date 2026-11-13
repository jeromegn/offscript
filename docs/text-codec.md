# TextEncoder and TextDecoder

The shared runtime implements the WHATWG TextEncoder and TextDecoder APIs in
the Wasm DSL in `vendor/jawsm/src/wasm.rs`. `src/text_codec.rs` installs their
late name data and selects inclusion. There is no encoding host import or
JavaScript wrapper for an embedder to ship. The normal runtime allocation,
collector and buffer-lifetime infrastructure still applies.

Current presence after the constructor follow-up: **16,200 Wasm bytes,
65,536 native text bytes (64 KiB), and +0.1573% warm-page instructions**.
The earlier speed-round and merged-main measurements remain below, followed
by the constructor follow-up. Defaults remain on.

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

The speed round starts at `9921b89b`; the implementation measurements below are
at `434677a2`. The JavaScript API, labels, streaming state machine and legacy
factory are unchanged. The original round remains recorded in
[measurements.json](text-codec/measurements.json).

Strings flatten once, and a one-byte ASCII string copies directly to its final
buffer. For unknown one-byte strings, a bulk scan discovers and caches ASCII in
the immutable string header. ASCII runs within mixed strings copy in bulk;
other scalars stay in the Wasm loop. A lookahead used to find a run is reused by
the next scalar, and Latin-1 bypasses surrogate checks. GC destinations receive
packed two/three/four-byte writes with one range check per scalar. Linear
storage keeps the cheaper width-specific byte stores.

For non-ASCII `encode`, one pass writes a private upper bound (two bytes per
Latin-1 unit, three per wide UTF-16 unit), then bulk-copies to an exact final
buffer. Neither the returned view nor its `.buffer.byteLength` exposes excess
capacity. ASCII keeps its direct exact allocation and avoids the one-pass setup's extra
flatten call when the flag is already known. Oversized bounds retain the
checked counting fallback. `encodeInto` writes the supplied storage directly;
external non-ASCII and shared destinations retain their bounded scratch and
single commit.

Decode selects storage once. The valid UTF-8 kernel writes one scratch UTF-16
array, commits BOM state only on success, and constructs the result in bulk.
BOM handling and final construction are shared by the GC/linear specializations.
Runs use bulk widening; packed continuation reads and surrogate-pair writes
avoid repeated element-address work. Invalid or incomplete input falls back to
the existing maximal-subpart/streaming machine. There is no per-sequence Wasm
call in the compiled kernel and no per-character concatenation.

The runtime uses SIMD128, already enabled in the vendored engine; no Wasm
proposal was enabled. Linear ASCII validation tests 64 bytes per iteration
with four v128 loads and one combined mask, then refines 16-byte blocks and a
byte tail. A GC byte array has no wide-load Wasm instruction. Adjacent compiler
primitives validate its range once and scan 16 bytes per native step, or widen/
narrow 16 units per step. Direct GC byte copies still use `array.copy` between
the canonical packed-byte array types. GC/linear transfers lower to the same
checked memmove primitive as bulk memory operations. These are engine-internal
operations, with portable DSL fallback bodies; no embedder function is needed.
External accessors retain their existing eight-entry ABI and now bulk-copy
between their memory and GC bytes. Names are recorded once while parsing; each function environment caches signature
validation. Ordinary compiler calls skip the cached index range without copying
a table.

External/shared inputs are snapshotted once per view, and wide GC input is
snapshotted only for the requested byte range. Their ASCII output currently
makes another bulk copy into string storage. Wide-byte extraction and shared
snapshot loops remain scalar Wasm. These paths have no per-byte host crossing,
but they are remaining copy/scan costs. Returned strings cannot alias mutable
input storage. No decoder state retains previous input or scratch buffers.

### Where the old ASCII instructions went

The 1 MiB benchmark's input was a `LinearBytes` Uint8Array: the allocator switches
to linear storage at 262,144 bytes. The 16-unit and 1 KiB inputs use GC byte arrays.
Disassembly at `9921b89b` gives **10 instructions per four-byte validation step
(2.5/byte)** and **15 instructions per copied byte**. The latter includes the
GC bounds check, address calculation, sign-extension/mask, two length reloads,
store and loop control. These account for 17.5 of the measured 17.9 instructions/
byte. The remaining approximately 0.4 includes array allocation/initialization,
GC, string wrapping, API and benchmark-loop work; those pieces were not sampled
separately. There was no per-byte string construction.

The new 1 MiB linear path measures about 0.66 instructions/byte, including the
validation pass, bulk copy, allocation and GC. Forced GC backing previously
measured 7.91 instructions/byte with the portable eight-byte OR scan; its native
SIMD primitive now measures 1.34. This includes the one-byte output allocation
and copy, rather than just the scan kernel.

| 1 MiB ASCII storage | Native before | Native after |
|---|---:|---:|
| GC bytes (resizable buffer) | 7.90 / 0.417 | 1.34 / 0.343 |
| Linear bytes, odd offset | 17.90 / 0.775 | 0.66 / 0.253 |

Dense non-ASCII conversion remains scalar. Its remaining instructions cover
sequence classification, range/error validation, code-point assembly, surrogate
handling, GC range checks, writes and scratch/result initialization. Dense mixed
decode is still about six times Node's instructions; there is no claim that this
round closes that gap. No SIMD UTF-8 multibyte converter was implemented.

## Measurements

Built only with `scripts/agent-cargo.sh build --bin ferroscript` (test262 profile),
against the specified Node 24.16.0 binary, pinned to CPU 16. All benchmark commands
ran in 8 GiB/zero-swap scopes. Counts are `perf stat -e instructions:u`, N minus
zero, divided by N times source UTF-16 length. Mixed input repeats `Aé中😀`;
decode therefore reads about two UTF-8 bytes per reported unit. ASCII units are
bytes. Both revisions use the same current benchmark generator, including the
same bindings; this matters for short-call overhead.

Each cell is **instructions/unit / ns/unit**. Instructions are medians of three
samples; times are the best elapsed-loop measurement.
Date.now has 1 ms resolution, so the fastest rows have visible quantization.
The host was shared: the one-minute load average across these batches ranged
from 1.57 to 3.31. Instructions are the primary comparison;
latencies remain sensitive to contention. All raw counts, samples and load
averages are in [round2.json](text-codec/round2.json).

### Native run, before and after, against Node

| Operation | Input | Units | Before | After | Node |
|---|---|---:|---:|---:|---:|
| encode | ascii | 16 | 83.61 / 4.062 | 84.30 / 4.062 | 255.27 / 11.875 |
| encodeInto | ascii | 16 | 113.37 / 5.000 | 113.55 / 5.312 | 61.25 / 3.125 |
| decode | ascii | 16 | 93.72 / 4.375 | 84.91 / 3.750 | 89.82 / 4.688 |
| encode | mixed | 16 | 160.37 / 6.562 | 150.19 / 6.250 | 290.91 / 13.125 |
| encodeInto | mixed | 16 | 167.49 / 6.875 | 166.42 / 6.875 | 82.01 / 3.438 |
| decode | mixed | 16 | 167.74 / 7.188 | 155.92 / 6.250 | 193.20 / 8.438 |
| encode | ascii | 1,024 | 1.55 / 0.119 | 1.56 / 0.119 | 21.39 / 0.924 |
| encodeInto | ascii | 1,024 | 1.90 / 0.119 | 1.90 / 0.119 | 12.21 / 0.507 |
| decode | ascii | 1,024 | 8.97 / 0.417 | 2.49 / 0.149 | 3.18 / 0.209 |
| encode | mixed | 1,024 | 79.88 / 2.891 | 58.14 / 2.056 | 56.40 / 2.086 |
| encodeInto | mixed | 1,024 | 59.54 / 2.116 | 57.85 / 1.997 | 36.45 / 1.132 |
| decode | mixed | 1,024 | 69.36 / 2.652 | 60.73 / 2.116 | 13.16 / 0.983 |
| encode | ascii | 1,048,576 | 11.10 / 0.775 | 0.15 / 0.447 | 16.67 / 1.013 |
| encodeInto | ascii | 1,048,576 | 11.00 / 0.387 | 0.05 / 0.015 | 11.07 / 0.387 |
| decode | ascii | 1,048,576 | 17.90 / 0.775 | 0.66 / 0.119 | 0.65 / 0.477 |
| encode | mixed | 1,048,576 | 70.99 / 3.368 | 57.60 / 2.816 | 51.94 / 2.354 |
| encodeInto | mixed | 1,048,576 | 50.20 / 1.818 | 49.20 / 1.669 | 35.43 / 1.118 |
| decode | mixed | 1,048,576 | 60.76 / 2.772 | 50.55 / 2.176 | 8.73 / 1.580 |

### Interpreter-only run

`FERROSCRIPT_TIER_THRESHOLD=inf ferroscript run --tiered`; built-in kernels stay
native. Node is shown in the preceding table.

| Operation | Input | Units | Before | After |
|---|---|---:|---:|---:|
| encode | ascii | 16 | 172.71 / 7.812 | 173.39 / 7.500 |
| encodeInto | ascii | 16 | 215.00 / 9.062 | 215.19 / 9.375 |
| decode | ascii | 16 | 191.49 / 8.438 | 182.67 / 7.812 |
| encode | mixed | 16 | 249.46 / 10.000 | 239.29 / 9.688 |
| encodeInto | mixed | 16 | 269.12 / 10.938 | 268.06 / 10.938 |
| decode | mixed | 16 | 265.52 / 11.250 | 253.69 / 10.312 |
| encode | ascii | 1,024 | 2.94 / 0.179 | 2.95 / 0.179 |
| encodeInto | ascii | 1,024 | 3.49 / 0.179 | 3.49 / 0.209 |
| decode | ascii | 1,024 | 10.50 / 0.477 | 4.02 / 0.209 |
| encode | mixed | 1,024 | 81.28 / 2.950 | 59.54 / 2.116 |
| encodeInto | mixed | 1,024 | 61.13 / 2.176 | 59.44 / 2.086 |
| decode | mixed | 1,024 | 70.91 / 2.712 | 62.27 / 2.205 |
| encode | ascii | 1,048,576 | 11.11 / 0.775 | 0.15 / 0.447 |
| encodeInto | ascii | 1,048,576 | 11.00 / 0.387 | 0.05 / 0.015 |
| decode | ascii | 1,048,576 | 18.00 / 0.790 | 0.76 / 0.119 |
| encode | mixed | 1,048,576 | 70.99 / 3.323 | 57.61 / 2.831 |
| encodeInto | mixed | 1,048,576 | 50.20 / 1.803 | 49.20 / 1.684 |
| decode | mixed | 1,048,576 | 60.28 / 2.772 | 50.21 / 2.310 |

### Fixed call cost

Empty-input calls, N minus zero, with the empty control loop subtracted. These
include generic builtin dispatch/argument handling, brand/options/view checks,
state reset and the API's result allocation; they are not isolated kernel costs.
The native control loop costs about 28 instructions/call; the interpreter's about
695. These roughly 1,050–1,460 native instructions are material for short inputs.
No change was made to the engine's general call ABI or typed-array dispatch.

| Empty call | Native instructions/call | Interpreter instructions/call |
|---|---:|---:|
| encode | 1,203.8 | 1,962.1 |
| encodeInto | 1,458.8 | 2,418.0 |
| decode | 1,053.4 | 1,950.5 |

### Counting versus one pass

A controlled comparison with the same earlier kernel, before subsequent packed
write/lookahead changes, chose the one-pass encoder at every requested size.
These are native mixed-input measurements; raw interpreter/Node results are in
the data file.

| Units | Count then write | Bound, write, exact trim |
|---:|---:|---:|
| 16 | 163.62 / 6.562 | 154.56 / 6.250 |
| 1,024 | 84.28 / 3.010 | 64.23 / 2.265 |
| 1,048,576 | 73.59 / 3.368 | 63.80 / 2.965 |

The tradeoff is temporary traffic: a 1 MiB wide string allocates a 3,145,728-byte
scratch array before its exact 2,097,151-byte result. It does not retain the
scratch after return. In a cached 64-call mixed-encode process, median maximum
RSS was 103,340 KiB for count/write and 56,284 KiB for one pass (three repetitions,
load 19.4–19.6). This is whole-process RSS, not live guest bytes. The lower RSS is
consistent with more frequent GC reclaiming weak linear buffers earlier; it
does not make the scratch free. The separate linear allocator still collects
at 64 MiB allocation pressure. Accounting for external bytes in GC pressure is
a broader follow-up worth measuring independently; its policy was not changed.

### ASCII runs in otherwise mixed text

A second workload repeats 63 ASCII characters followed by `é中😀`, sliced to the
requested UTF-16 length. This exercises the run paths rather than dense alternating
scalars. At 16 units the slice is entirely ASCII. Cells retain the same instructions/ns format. The run
probe has two repetitions per engine and input. It precedes the final saving
of one cached flatten call for known ASCII (implementation `20bb6777`); the
primary table includes that final change.

| Operation | Units | Native before | Native after | Node |
|---|---:|---:|---:|---:|
| encode | 16 | 83.61 / 4.062 | 84.86 / 4.062 | 269.31 / 12.812 |
| encodeInto | 16 | 113.36 / 5.312 | 113.55 / 5.312 | 73.58 / 3.750 |
| decode | 16 | 93.72 / 4.375 | 84.91 / 4.062 | 90.58 / 4.688 |
| encode | 1,024 | 64.68 / 2.354 | 12.17 / 0.596 | 31.41 / 1.252 |
| encodeInto | 1,024 | 47.73 / 1.609 | 12.00 / 0.566 | 16.86 / 0.566 |
| decode | 1,024 | 42.33 / 2.116 | 9.41 / 0.417 | 8.80 / 0.626 |
| encode | 1,048,576 | 59.06 / 2.563 | 11.81 / 0.954 | 26.50 / 1.296 |
| encodeInto | 1,048,576 | 41.69 / 1.356 | 9.66 / 0.387 | 15.56 / 0.447 |
| decode | 1,048,576 | 36.97 / 2.071 | 8.07 / 0.373 | 4.69 / 1.162 |

## Cost of inclusion at the codec-isolated revision

The option remains `JavascriptOptions.text_codecs`, default on for Script and
Browser, forced off for Test262. The optional legacy factory and replacement of
the writable/configurable globals require no new embedder setup. Private
`func/fs_codec_*` and `func/fs_scalar_body_fs_codec_*` compiler helpers are no
longer exported: JavaScript entrypoints are captured by function references.
This avoids host-entry trampolines and export bookkeeping. These private names
are not an embedder API. Rebuild precompiled runtimes after updating the engine.

The following artifacts come from the **same source and CLI compilation policy**
with the field false/true, including module-wide inlining. Native text is the
page-padded `.text` section of the serialized runtime. Serializer metadata and
read-only data are included only in the final row.

| Runtime artifact | Disabled | Enabled | Inclusion delta |
|---|---:|---:|---:|
| Wasm bytes | 1,708,560 | 1,723,094 | +14,534 |
| Native text bytes | 8,290,304 | 8,351,744 | +61,440 |
| Serialized native artifact bytes | 12,248,456 | 12,343,512 | +95,056 |

Native inclusion is **61,440 bytes (60 KiB)**, below the previous round's 64 KiB
and the 64 KiB default-on limit. Wasm inclusion is 1,310 bytes larger than the
previous 13,224-byte result. The warm runtime's native text is unchanged from
the retained `9921b89b` binary; its Wasm grows by 1,310 bytes. The compiler
executable also contains the DSL generator and compiler primitives independently
of the runtime option; these runtime numbers do not purport to remove compiler
implementation code from that executable.

Seven alternating warm visits to `/data/ferro-agents/shared-bench/page.js`,
`run --tiered`, enabled versus a disabled-default probe binary built from the
same final source. Each cache was primed first; counted processes had no timing
diagnostics enabled.

| Warm page counter | Disabled median | Enabled median | Change |
|---|---:|---:|---:|
| User instructions | 155,437,618 | 155,662,586 | +224,968 (+0.145%) |
| Page faults | 3,963 | 3,945 | -18 |
| Minor faults | 3,962 | 3,945 | -17 |
| Major faults | 0 | 0 | +0 |

The load average was 1.73–1.73. Fault counts depend on residency. The
instruction increase is below 0.3%, so defaults remain on. A separate comparison
against the retained `9921b89b` binary is also in the raw data; the disabled versus
enabled comparison above isolates presence from the speed round.

Idle guest heap, without touching either codec:

| GC heap bytes | Disabled | Enabled | Inclusion delta |
|---|---:|---:|---:|
| Allocated before collection | 484,088 | 486,432 | +2,344 |
| Live after collection | 366,056 | 368,040 | +1,984 |

These are guest GC bytes, separate from native code, host allocator metadata,
retained linear pages and temporary compilation memory. No growing scratch
pool or persistent input cache was introduced.

## Validation and reproduction

The original encoder/decoder tests and expected output remain unchanged. New
`text-codec-runs.js` output was generated by the specified Node binary. It covers
7/8/15/16/17/31/32/33/63/64/65 boundaries, multibyte straddles, odd offsets,
stream splits, every destination size around a mixed run, resizable/linear/GC
views and wide storage. The existing external-memory library fixture also runs
it against a genuine external buffer. Existing invalid/streaming/BOM/detachment
coverage remains in the original tests.

- Five codec scripts passed in native, threshold-2 tiered and interpreter-only
  modes: 15 checks. The same 15 passed with native primitives disabled, exercising
  the portable DSL bodies.
- `scripts/agent-cargo.sh test --test js_regressions`: **1,526 passed**, default
  and unoptimized variants.
- `scripts/agent-cargo.sh test --lib`: **510 passed, 24 ignored**. The first run
  caught mismatched full/filtered storage-specialization signatures; it was fixed,
  and the unchanged failing test and full library suite then passed.
- The final known-ASCII encoder adjustment also passed its unoptimized
  regression and all 15 codec/mode checks before the broad suites were rerun.
- Inclusion/heap/artifact probe passed, including absent Test262 definitions.
- `python3 scripts/agents.py check --path .`: passed. No Test262 was run; the CLI
  suite was not requested in this round.

Full suites ran in foreground 24 GiB/zero-swap scopes, with timeouts and logs.
Round-two logs are in [text-codec/round2-logs/](text-codec/round2-logs/). Use
`benchmarks/text-codec/measure.py` and `presence.py` in 8 GiB scopes. The measurement
script accepts `--sizes`, `--kinds runs`, `--storage gc|linear`, and empty input
(`--sizes 0`) plus `--operations control` for fixed-call probes. A separate fresh
cache is required when using its diagnostic `--bulk-off`; the pretranslation
cache also keys on that lowering mode. To reproduce inclusion artifacts/heap,
set `FERROSCRIPT_CODEC_COST_DIR` and run
`scripts/agent-cargo.sh test --lib -- text_codec::tests::inclusion_and_layout --nocapture`.

Not implemented in this round: SIMD multibyte UTF-8 conversion, elimination of
all GC element/range checks, ownership reuse for snapshotted ASCII, or optimized
wide/shared input snapshots. UTF-16LE speed was unchanged. Legacy encoding tables,
native UTF-16BE, TextEncoderStream/TextDecoderStream and Node-only inspection/
error-code extensions remain outside the implementation; other labels use the
existing optional factory. A next experiment is a bounded linear UTF-16 scratch
kernel with Wasm SIMD multibyte conversion and one bulk GC construction; its
extra copies must beat the current small-input cost and fit the native budget.

## Required final main merge

The final fetch brought `origin/main` commit `d6f9ef9e` (native length, string
method and Uint8 store paths). It was merged as `44a55353`. The codec-isolated
before/after tables above deliberately keep implementation `434677a2` separate
from those upstream changes. The entire matrix was then repeated on the merged
head (two samples): native instructions differed by at most 0.0041/unit, and
interpreter instructions by at most 0.0028/unit. Thus the codec conclusions
remain unchanged. Post-merge samples are recorded separately in round2.json.

Post-merge isolated inclusion, with the same merged source and CLI policy:

| Artifact | Disabled | Enabled | Delta |
|---|---:|---:|---:|
| Wasm bytes | 1,710,471 | 1,725,005 | +14,534 |
| Native text bytes | 8,298,496 | 8,364,032 | +65,536 |
| Serialized bytes | 12,262,248 | 12,357,312 | +95,064 |

Seven alternating merged warm-page visits:

| Counter | Disabled median | Enabled median | Change |
|---|---:|---:|---:|
| User instructions | 155,470,472 | 155,671,792 | +201,320 (+0.129%) |
| Page faults | 3,976 | 3,948 | -28 |
| Minor faults | 3,976 | 3,948 | -28 |
| Major faults | 0 | 0 | +0 |

Load was 48.96–48.96; instructions remain the primary measure.
The merged native inclusion is exactly 64 KiB (the isolated codec revision was
60 KiB). The native and startup-instruction limits still pass, so defaults stay on.

The merged library suite passed 510 tests with 24 ignored; all 15 codec/mode
checks passed. The merged JavaScript suite passed **1,532 cases** across default
and unoptimized variants. The final agent-worktree check also passed. No Test262
was run, and nothing was pushed.

## Constructor and empty-call follow-up

This follow-up compares `b6a4e5ae` with `eb9c224b`. The previously reported
9921b89b constructor counts used a different loop/compiler revision; the
comparisons below use identical source and command lines on both binaries.
`benchmarks/text-codec/fixed.py` runs 200,000 calls, subtracts an otherwise
identical zero-iteration process, and takes the median of three instruction
counts. Its truthiness/checksum control costs about 196 instructions/iteration;
the earlier throughput driver used a different checksum and control. Both full
loop-iteration costs and control-subtracted call costs are provided so those
harness differences are explicit. The object-literal/one-read scale row costs
456 instructions/iteration here. Raw counts, samples and loads are in
[round3.json](text-codec/round3.json).

| Native case | Before instructions/iteration | After instructions/iteration | Before instructions/call, less control | After instructions/call, less control |
|---|---:|---:|---:|---:|
| `new TextDecoder()` | 1,379.6 | 760.6 | 1,183.6 | 564.6 |
| `new TextDecoder("utf-8")` | 2,543.8 | 790.7 | 2,347.8 | 594.7 |
| `new TextDecoder("utf8")` | 2,492.8 | 788.7 | 2,296.8 | 592.7 |
| `new TextDecoder("utf-16le")` | 3,503.8 | 798.6 | 3,307.9 | 602.6 |
| `new TextEncoder()` | 1,201.6 | 679.5 | 1,005.6 | 483.5 |
| `decode()` | 1,038.5 | 856.5 | 842.5 | 660.5 |
| `decode(empty Uint8Array)` | 1,169.5 | 993.5 | 973.5 | 797.5 |
| `encode()` | 1,016.8 | 846.9 | 820.8 | 650.9 |
| `encode("")` | 1,115.8 | 945.9 | 919.9 | 749.8 |
| `encodeInto("", destination[16])` | 1,684.7 | 1,069.6 | 1,488.7 | 873.5 |

The explicit literal label now adds **30.1 instructions** for `utf-8`, **28.1**
for `utf8`, and **38.0** for `utf-16le`, including the different argument count.
Static literals compare their length and packed UTF-16 words directly; ordinary
String values compare with the existing flat-string literal helper. Neither
common flat-string path makes a normalized copy or iterates aliases. Other
labels, boxed strings and objects retain the original normalization and
fallback factory path, including one ToString and its observable side effects.

### Where the fixed work goes

- Constructors still validate new.target and allocate the required fresh
  ordinary object. Decoders also allocate independent streaming state; encoders
  now share their immutable, inaccessible brand record. The intrinsic identity
  guard skips generic prototype lookup only when new.target is that exact
  constructor. Its non-writable/non-configurable own prototype makes this safe.
  Subclasses, Reflect.construct and primitive/custom prototypes retain the
  existing observable lookup and fallback. Comparing the constructor with an
  explicit empty options object estimates about 504 instructions saved by the
  prototype path; the no-options decoder saves another approximately 115.
  These are differential estimates, not isolated per-helper counters.
- Undefined constructor options bypass validation, name lookup and both option
  helper entries. Undefined decode options likewise bypass the stream lookup.
  Explicit dictionaries still perform the same reads in the same order. An
  empty options object still adds about 1,031 instructions to construction and
  537 to decode on the final binary: generic dictionary access remains costly.
- Ordinary native constructors, encode and encodeInto have scalar argument
  entries, so small eligible calls do not allocate a JSArgs vector. Decoder
  decode retains the general vector ABI because a legacy delegate can observe
  the original argument vector, including extra arguments. Zero arguments use
  the runtime's shared empty vector; a supplied view still takes that general
  path. Empty-view decode costs about 137 instructions more than decode().
- Calls retain generic method/constructor dispatch and execution-context work,
  constructor metadata, brand checks and non-constructor checks for methods.
  Instruction sampling names fs_call_scalar_explicit, scalar dispatch and
  constructor metadata among the major remaining symbols; samples are coarse
  and are not additive exact attribution for inlined helpers. No encoding host
  call was introduced. General call-protocol changes were left outside this
  codec follow-up.
- Empty decode validates the source/options and updates streaming/reset state,
  then returns before storage/kernel/scratch setup. Pending prefixes still
  enter the exact streaming machine, including fatal empty flushes. It returns
  a primitive empty string wrapper. Empty encode skips the count/kernel work
  and shares the ordinary exact output-allocation path; it must still produce
  a fresh Uint8Array and ArrayBuffer/view records. An explicit empty literal
  still incurs StaticString-to-String conversion. Tiny nonempty calls retain
  the existing tight kernels and required result allocations.
- encodeInto validates its primitive source, destination brand, kind and live
  length even when empty. Its fresh `{ read, written }` now shares one lazily
  created immutable property shape, following fs_iterator_result's existing
  pattern. Values and object identity remain fresh; own data properties retain
  their order/attributes and do not invoke inherited setters. This removes two
  general property writes/descriptor paths. The cache holds exactly one shape
  for the runtime lifetime, without retaining call inputs/results.

For 16 ASCII units, the old 113.55 instructions/unit are 1,816.8 instructions
per call: about **1,488.7 (81.9%)** are the measured empty-call floor. The new
75.04 instructions/unit are 1,200.6/call, of which **873.5 (72.8%)** are fixed.
For the mixed row, the same fixed floor is 42.7% of the new total. These are
whole API costs; checksum/property-read differences prevent interpreting the
remainder as an isolated kernel measurement.

### Sixteen-unit measurements

Instructions are medians; times are the fastest elapsed-loop sample, as in the
previous tables. A five-sample native/Node repeat excludes CPU 16 and its SMT
sibling 0 from this worktree's concurrent tests. The shared host was busy (load
averages 33.32–37.43 for this repeat), so the ns comparisons remain noisy; no
latency regression conclusion is supported by these short batches. All initial
three-sample and interpreter-only measurements are retained separately in the
raw JSON. The six rows below use the same 16-unit inputs as the previous round.
Each cell is **instructions/unit / ns/unit**.

| Operation | Input | Before native | After native | Node (after batch) |
|---|---|---:|---:|---:|
| encode | ascii | 84.30 / 4.062 | 81.80 / 4.375 | 253.97 / 16.875 |
| encodeInto | ascii | 113.55 / 5.312 | 75.04 / 3.750 | 59.67 / 3.125 |
| decode | ascii | 84.91 / 4.062 | 81.35 / 6.562 | 87.30 / 5.000 |
| encode | mixed | 150.19 / 6.250 | 150.20 / 5.938 | 286.90 / 15.312 |
| encodeInto | mixed | 166.42 / 7.188 | 127.91 / 5.312 | 82.91 / 3.750 |
| decode | mixed | 155.93 / 6.875 | 152.37 / 10.000 | 190.48 / 8.438 |

Interpreter-only, same inputs (three samples):

| Operation | Input | Before | After |
|---|---|---:|---:|
| encode | ascii | 173.39 / 7.812 | 170.90 / 14.375 |
| encodeInto | ascii | 215.19 / 12.188 | 176.67 / 14.062 |
| decode | ascii | 182.68 / 8.125 | 179.11 / 8.125 |
| encode | mixed | 239.29 / 9.688 | 239.29 / 18.750 |
| encodeInto | mixed | 268.07 / 11.250 | 229.54 / 17.188 |
| decode | mixed | 253.70 / 10.938 | 250.13 / 10.938 |

### Presence and checks

The first empty-encode draft duplicated its allocation path and measured 68 KiB
of native inclusion. The final version shares that allocation path and returns
to **64 KiB**, exactly the previous round's text cost. No compiler or host ABI
change is needed. Precompiled runtimes must be rebuilt as with any runtime code
change; text_codecs, Script/Browser defaults, Test262 exclusion, the legacy
factory and replacement of writable/configurable globals are unchanged.

| Artifact | Disabled | Enabled | Delta |
|---|---:|---:|---:|
| Runtime Wasm bytes | 1,710,471 | 1,726,671 | +16,200 |
| Native text bytes | 8,298,496 | 8,364,032 | +65,536 |
| Serialized native bytes | 12,262,248 | 12,357,992 | +95,744 |

The disabled artifact is byte-size identical to the preceding merged-main
probe; all changes are within codec-only paths. Seven alternating warm-page
visits in tiered mode produced these medians:

| Counter | Disabled | Enabled | Change |
|---|---:|---:|---:|
| Instructions | 155,466,701 | 155,711,314 | +244,613 (+0.157%) |
| Minor/page faults | 3,976 | 3,956 | -20 |
| Major faults | 0 | 0 | +0 |

Load average was 31.77. Presence remains below the 0.3% instruction limit and
at the 64 KiB text limit, so defaults stay enabled. Idle live guest heap is
366,056 bytes disabled and 368,072 enabled: **+2,016 bytes**, 32 bytes above the
previous round for the immutable shared encoder brand. Pre-GC startup
allocation is 484,088 versus 486,464 bytes (+2,376).

The old encoder/decoder tests remain unchanged. The new Node-generated
text-codec-construction regression covers the fast spellings and representations,
boxed String, side-effectful/throwing ToString, uppercase, leading whitespace,
embedded NUL, subclass construction, Reflect.construct custom/primitive
prototypes, option-read prefix ordering, result property attributes/mutation,
inherited setters, and empty streaming/fatal flushes. All six codec scripts
passed in native, threshold-2 tiered and interpreter-only modes (18 checks).
The final broad check results are recorded below. All checks use foreground,
timeout-bound 24 GiB/zero-swap scopes; benchmarks use 8 GiB scopes. No Test262
campaign was run. No new legacy encoding, multibyte SIMD converter, general
call ABI change or larger-input throughput study was attempted in this short
follow-up. The previous round's large-input measurements remain the reference.

Final validation at runtime commit `eb9c224b`:

- Six scripts in all three modes: **18 passed**; existing encoder/decoder source
  and expected output are byte-for-byte unchanged from b6a4e5ae.
- `scripts/agent-cargo.sh test --test js_regressions`, both default and
  unoptimized variants: **1,534 passed, 0 failed**.
- `scripts/agent-cargo.sh test --lib`: **510 passed, 24 ignored, 0 failed**.
- Inclusion/artifact/heap probe: passed, including the absent Test262 runtime.
- `python3 scripts/agents.py check --path .` and `git diff --check`: passed.
- Final `git fetch origin && git merge origin/main`: already up to date
  (`origin/main` at d6f9ef9e); no push.


---

Raw evidence files over 30 KiB that this note links to are not on `main`, to keep the repository small. They are on branch `agent/text-decoder` at commit `a358231a`.
