# Intl first-use compilation

The starting point is `7b1fc4d756949ea9318f2e5b2195f86f71db4af4`. In that
build, the linked runtime instantiates one Intl Wasm module at first use.
That module's 600 defined functions occupy 760,467 Wasm bytes. Its code
section contains 727,761 bytes including the body-size prefixes. The previous
round's isolated guest cache miss went from 8.46 to 10.36 billion instructions
after adding the new services.

## Batched guest layout

The linked runtime compiles the core and the formatting operations needed
at first use as one Wasmtime module. Directly named Intl constructors and
functions contribute a bitmask when a unit is compiled. Each unit records
its hint when linked, so scripts linked before a page begins contribute
to the same first batch. The first operation contributes its actual family
and consumes the accumulated hint. NumberFormat and PluralRules share one family.
RelativeTimeFormat and DurationFormat also enroll NumberFormat. ICU data
is still decoded when requested by the selected operations.

Name discovery is a compilation hint. For example, a branch can name an
operation it never calls, while a computed property or a later-loaded unit
can call a family absent from the hint. The latter case resolves through
an initially deferred guest table entry. Loading that family patches its
entry once. It imports the running guest's existing memory, stack pointer,
formatters and function table. The next call stays in Wasm. A program
that names only NumberFormat uses one native cache file and instantiates
one module. For a script that names every family, the original guest is
already the right batch.

The native key includes the original guest's SHA-256, the mask, the
executable build and the engine configuration. A cache hit skips
re-encoding and uses the same runtime dispatch entry as a whole module.
The host import still receives engine index 3. The Rust loader reads the
temporary hint from the existing buffer-address global. Other hosts can
ignore the hint and install the whole guest.
The ordinary file cache bounds the on-disk variants. In-process caching
keeps eight batches per engine across up to four engines. Two live
stores can instantiate different batches. Their guest memory is separate
and their shared native bodies can have separate file-backed mappings.
Late modules contain their own bodies and reuse the active core.

An explicitly enabled exact-target distribution package supplies one
whole Intl module for any workload. This keeps one copy of the shared
code in the package. Private cache warming prepares the single-family
batches and the complete batch. There are no new Cargo defaults. The
standalone whole-module linker retains the original dispatch ABI.

## First split

The original split and its measurements are preserved below for
comparison. The batched implementation's results are at the end.

The linked runtime loads a common module for I/O and locale negotiation, then
loads a component when an operation needs it. NumberFormat and PluralRules
share one component. RelativeTimeFormat uses the number formatter, and the
digital DurationFormat probe needs both duration metadata and NumberFormat.
Reading a lazy constructor can still compile the common module to fetch its
JavaScript factory. The component behind that constructor waits for its first
operation. The standalone whole-module linker retains its original dispatch
ABI and statically includes the guest as before.

The build walks direct calls and the initial Rust function table, taking
the transitive closure of all targets of a matching indirect signature.
Functions reachable from multiple components are emitted once in the
common module. Components share the guest stack pointer, linear memory,
formatter caches, allocator and indirect-call table. This keeps one copy
of the existing Intl data and avoids copying JS operands between guest
instances. A compact build-time plan and Wasm SHA-256 digests let a native
cache hit skip reconstruction and decoding of the Wasm. The cold path
re-encodes and compiles the requested component's bodies. A zero-length
dispatch table in the linked runtime grows on first use, so unused components
need no eager per-instance function references or slot globals.
The in-process module cache retains the four most recently added Wasmtime
engines. Side modules follow the existing core function reference in their
runtime's dispatch table to its defining instance. The table already selects
the correct owner for a store with more than one linked runtime.

The core defines the mutable stack global in Wasm. Each side imports that
same definition. The private immutable relocation storage in
[link-globals.md](link-globals.md) applies to JavaScript unit linking.
Intl's Wasm-to-Wasm imports share the existing guest definitions.

Cold compilation publishes serialized native code directly to the existing
private cache and maps the published file. This keeps anonymous executable
pages out of the normal cold path. A failed write or mapping can use the bytes
that were compiled locally. With the private cache disabled, compilation
works directly in memory.

## Measurement

The starting CLI was built before the changes through `scripts/agent-cargo.sh`.
The scope commands below use the wrapper's `test262` profile. The profile name
is separate from running the Test262 suite.

`bench/intl/cold/first-use.py` measures elapsed time with `performance.now()`
immediately before the constructor or function access and after the formatted
result. A private cache retains the runtime, user script and other engines.
Each cold sample removes only the Intl native files in that cache. The
next process measures the same call using the restored files. Each still
constructs its JavaScript objects and loads locale payloads into a fresh store.
The instruction count is `perf stat -e instructions:u` for the entire process
minus the matching empty-operation script. Raw counts and wall times are both
retained. The script alternates the starting and final CLI. One-worker samples
use CPU 2 and `RAYON_NUM_THREADS=1`. The default samples use the configured 32
logical CPUs with Rayon's normal parallelism. The standalone compiler probe
also runs with parallel compilation disabled entirely.

`memory.py` reads RssAnon from the exact child PID before and after one
operation with the result held alive. It alternates binaries and records both
absolute readings and their difference. Fresh and cached native files are
reported separately. The process is sampled as it awaits the next timer, so
residual compilation allocations are included on the cold path.

`examples/intl_guest_probe.rs` measures full standalone Wasm validation and
native compilation for the exact guest bytes. Its diagnostic build uses
`compiler-timing`. The compile phase logger records module decoding and
preparation, Cranelift work, and linking. Per-function compiler timings are
grouped by original Wasm body size. Body validation is fused with Wasm
translation during actual compilation. Standalone validation is a control
and cannot be added to the profile as an additional phase. Parallel class
totals sum elapsed work on workers and can exceed the wall-clock compile time.

The guest coverage probe inserts an entry marker into every body of an
independent diagnostic copy, then issues NumberFormat's real guest operands.
This identifies executed functions directly, including those that Cranelift
would otherwise inline. The shipping copy contains no counters. The decoder
probe uses a temporary copy of our guest sources and wraps ICU4X postcard
decoding only at provider call sites. It leaves payload lookup, copying and
formatter creation outside the decoding interval. Factory times are measured
with property reads alone, with diagnostic module-load timings removed.

## Code reached and locale payloads

The original decimal operation enters 51 guest functions (144 entries).
Construction's default-numbering-system query enters 24 and the union
contains 54 functions. A repeat format enters 34 functions (59 entries).
The revised guest has 613 Wasm bodies in the 744,005-byte source image.
With the same operands it enters 54 functions on the first format and 37 on
a repeat. The first NumberFormat use compiles 219 common and 118 number
bodies. That is more than the trace for one call because the components cover
other formatting options, plural rules and conservative indirect targets.

The decimal probe requests two postcard payloads, 18 bytes for the default
numbering-system query and 20 bytes for the explicit `latn` symbols. There
are no payload lookups for the repeated format. Across 11 diagnostic copies
of fresh stores, median decoding time for construction and first format
was 0.00040 and 0.00044 ms before and 0.00048 and 0.00048 ms after. Format
decodes the cached default symbols as well as the new `latn` symbols. The
timings include the boundary of the timer callbacks.

Use `bench/intl/cold/first-use.py CANDIDATE --reference BASELINE --out first.json`
for the wall and instruction samples, and `bench/intl/cold/memory.py` with
the same binary arguments for RssAnon. For compiler attribution, build
`--example intl_guest_probe --features compiler-timing` with the agent
wrapper and run `bench/intl/cold/compile-phases.py` on the baseline and
candidate Wasm images. The standalone Wasm probe also accepts `trace` and
`decode`. The decoder input is prepared by
`bench/intl/cold/prepare-decode-probe.py` and built with the same guest linker
flags as the ordinary image.

## Alternatives evaluated

The following prototypes were measured against the pre-JSPI build at
`7b1fc4d7`. The cold column is the one-worker decimal call, which
includes construction. Steady instruction deltas use the 1,000-to-10,000
call interval. Negative values mean fewer instructions.

| Prototype | Cold billions | Currency steady | Range steady |
| --- | ---: | ---: | ---: |
| Direct imports between guest components, normal Cranelift settings | 4.499 | +0.76% | +1.41% |
| Same partition, Cranelift Speed with inlining disabled | 3.841 | +4.17% | +6.37% |
| Same partition, Cranelift None with inlining disabled | 3.086 | +15.59% | +22.28% |
| Shared table, Rust `opt-level=3` | 4.924 | −1.59% | +2.55% |
| Shared table, Rust `opt-level=2`, before range cache reuse | 4.792 | −1.79% | +2.42% |
| Shared table, Rust `opt-level=s` | 4.121 | +3.95% | +12.05% |
| Shared table, Rust `opt-level=z` | 4.316 | +20.34% | +37.10% |

Direct imports increased retained anonymous memory in the warm mixed
probe by about 150–180 KiB. A table per signature and typed function globals
also added warm memory. A GC struct of function references regressed the
steady range probe by 60.49%. The final partition uses one table for both
Rust's indirect calls and cross-component calls. Rust `opt-level=2`
keeps the full guest 16,462 bytes smaller than the starting guest. Reusing
the locale string and the range formatter brings the steady range probe
inside its 2% budget. Cranelift retains the embedding engine's normal
optimization and inlining settings. In a separate whole-module control,
SpeedAndSize took 796 ms to compile versus 797 ms for Speed on one worker.

On the final base, a prototype compiled only the NumberFormat component
with Cranelift Speed and no inlining. Against the ordinary partition,
decimal went from 4.784 to 4.591 billion instructions and 448 to 430 ms
on one worker. With default threads it went from 4.961 to 4.713 billion
instructions and 125 to 209 ms in the same alternating run. The largest
steady instruction increase was 0.12% for ranges. The default-thread
latency result favored keeping the ordinary settings.

## Optional native artifacts

The existing runtime package producer can precompile the individual
components. The package index binds the SHA-256 of each component's actual
Wasm and the SHA-256 of Wasmtime's framed target and compilation
compatibility record. That record includes the ISA and compiler flags,
WebAssembly features, tunables and artifact ABI. The outer package identity
also binds the Ferroscript and vendored source, semantic Cargo features and
build target. A mismatch is a package miss. Wasmtime independently validates
compatible artifacts before mapping them. The private cache and JIT remain
available after a miss.

`ferroscript precompile --out DIR --target native --config cli` produces
the exact-target CLI package on the deployment architecture. An embedder
can pass its own configured engine to `ferroscript::precompile_runtimes`.
The existing `FERROSCRIPT_PRECOMPILED_DIR` environment variable and
`set_precompiled_runtime_dir` API apply to external packages without a
Cargo feature. For the optional single-file distribution, embedders can
enable `embed-precompiled-runtimes` with `default-features = false`.
`FERROSCRIPT_PRECOMPILE_TARGET=native` selects the native target for that
build. Match the deployed engine's exact configuration and target.

The measured native CLI package contains 2,306,496 bytes of Intl code,
including 937,192 bytes for common and NumberFormat alone. The full package
with the runtime and other engines is 23,634,822 bytes. At zstd level 19
the Intl share is 799,582 bytes, including 344,184 bytes for common and
NumberFormat. A one-profile embedded build added 6,084,144 bytes to the
ordinary candidate CLI. The ordinary build includes the new partitioner
and indexes, with a net 135,992-byte increase over main.

| Deployment and probe | One worker ms / million instructions | Default threads ms / million instructions |
| --- | ---: | ---: |
| External sidecar, decimal | 0.560 / 0.865 | 0.391 / 0.856 |
| External sidecar, mixed | 10.109 / 55.821 | 8.245 / 55.926 |
| Embedded package, decimal before extraction | 2.416 / 15.560 | 2.339 / 15.566 |
| Embedded package, mixed before extraction | 22.272 / 92.171 | 13.141 / 92.267 |
| Embedded package, decimal after extraction | 0.548 / 0.920 | 0.503 / 0.918 |
| Embedded package, mixed after extraction | 8.800 / 57.074 | 8.838 / 57.187 |

Cold package measurements start with the private Intl cache empty and
leave the OS page cache alone. The embedded probe also evicts extracted
Intl artifacts by name from the producer index. Its first call includes
zstd decoding and atomic publication to the private cache. A conservative
baseline package fell back to JIT under the native engine. The diagnostic run
took 586 ms and 4.785 billion instructions on one worker. The default
build stays within 300 KiB. Embedding even the compressed two-component
numeric code would exceed that limit, so native packaging remains opt-in.

With default compile threads, the external sidecar added 96 KiB of
RssAnon on the decimal call and 2,528 KiB on the mixed call. The embedded
build added 848 and 3,208 KiB on those first calls with extraction, and
96 and 2,544 KiB once extracted.

Tier 0 interprets the JavaScript caller and the lazy factories. The ICU
guest is Wasm and still needs native code in that engine. A second
interpreter engine would need a way to share the guest's memory and
formatter state across engines. Exact-target packages avoid the compilation
stall where that trade is acceptable. The explicit `runtime::precompile`
API can also populate the normal cache ahead of page load. Page execution
does not enqueue speculative compilations for untouched components.

## Compile and load breakdown

The standalone profile isolates Wasm structure decoding and preparation, then
Cranelift translation, validation, inlining and code generation, then native
linking. Full validation is a separate control that repeats the body work.

| Threads and module | Wasm bytes | Bodies | Full validation control (ms) | Module decode and prepare (ms) | Function pipeline (ms) | Native link (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One worker, Original guest | 760,467 | 600 | 15.93 | 0.93 | 815.73 | 3.87 |
| One worker, Common | 145,090 | 219 | 2.81 | 0.34 | 164.77 | 0.90 |
| One worker, NumberFormat | 162,661 | 118 | 3.76 | 0.20 | 222.05 | 0.93 |
| Default threads, Original guest | 760,467 | 600 | 2.94 | 0.99 | 105.26 | 4.98 |
| Default threads, Common | 145,090 | 219 | 1.68 | 0.38 | 54.34 | 1.22 |
| Default threads, NumberFormat | 162,661 | 118 | 1.91 | 0.26 | 57.90 | 1.39 |

Per-function phase totals from the instrumented run are in worker-ms.
Each cell is the original / common / number value. Sums can exceed elapsed
wall time when work overlaps. Translation totals include retranslation after
inlining. Other compiler work is included in the function-pipeline column above.

| Wasm body bytes | Bodies | One-worker translation | One-worker codegen | Default translation | Default codegen |
| --- | ---: | ---: | ---: | ---: | ---: |
| <64 | 47 / 46 / 0 | 2.92 / 0.38 / 0.00 | 3.51 / 3.21 / 0.00 | 0.71 / 0.99 / 0.00 | 5.46 / 6.01 / 0.00 |
| 64–255 | 143 / 69 / 30 | 3.02 / 1.76 / 1.05 | 34.05 / 19.22 / 7.83 | 5.97 / 3.44 / 3.28 | 49.65 / 28.33 / 13.10 |
| 256–1023 | 261 / 80 / 57 | 29.63 / 9.30 / 9.88 | 143.24 / 46.00 / 37.18 | 51.59 / 16.54 / 18.41 | 208.51 / 65.14 / 56.07 |
| 1024–4095 | 120 / 22 / 22 | 48.25 / 9.78 / 9.36 | 202.53 / 43.79 / 42.22 | 90.72 / 16.30 / 17.07 | 278.07 / 54.35 / 61.93 |
| >=4096 | 29 / 2 / 9 | 41.32 / 2.31 / 12.21 | 299.14 / 17.12 / 94.40 | 90.74 / 3.60 / 21.67 | 421.13 / 18.80 / 120.87 |

Live CLI diagnostics for decimal, in ms. “Other” is the first-call interval
after subtracting module work and instantiation. It includes JS option
handling, host lookups, marshalling, data decoding and formatting.
Baseline publication is estimated by subtracting its native compile timer
from total module work, so it also includes the cache lookup. Candidate
publication includes the final file map. The phase clocks overlap with the
total first-call interval.

| Threads and binary | Cold partition | Cold publication | Cold instantiation | Cold other | Warm module map | Warm instantiation | Warm other |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| One worker, before | 0.000 | 0.672 | 0.096 | 0.474 | 0.126 | 0.054 | 0.212 |
| One worker, after | 4.300 | 0.800 | 0.147 | 0.272 | 0.376 | 0.140 | 0.541 |
| Default threads, before | 0.000 | 0.485 | 0.085 | 0.247 | 0.105 | 0.049 | 0.204 |
| Default threads, after | 4.400 | 0.600 | 0.113 | 0.269 | 0.156 | 0.064 | 0.218 |

The next table isolates the lazy JavaScript factories. It is the warm
property access interval after subtracting module work and instantiation,
so it includes fetching source and creating the JS constructor or function.

| Factory | One worker ms | Default threads ms |
| --- | ---: | ---: |
| Locale | 4.577 → 4.549 | 4.527 → 4.526 |
| supportedValuesOf | 3.536 → 3.478 | 3.388 → 3.285 |
| DisplayNames | 3.982 → 3.961 | 3.754 → 3.468 |
| Segmenter | 3.821 → 3.867 | 3.856 → 3.566 |
| DurationFormat | 4.453 → 4.222 | 4.484 → 4.353 |

## End-to-end first use

The end-to-end reference below is origin/main at `894d700f`, built from the
same checkout before merging the Intl changes. Wall times are medians of
seven alternating fresh processes. The first NumberFormat call is 43.5%
cheaper than the pre-Intl-parts 8.46-billion-instruction baseline with one
worker and 41.3% cheaper with default threads. The default-thread median
was 9 ms slower than main in this run. Compiling and publishing common
and NumberFormat code in sequence creates a barrier that the original
single compilation avoided. The intentionally mixed workload reaches
all the components and pays additional compiler and linking work.

### One worker

| Operation | Cold ms | Cold billion instructions | Warm ms | Warm million instructions |
| --- | ---: | ---: | ---: | ---: |
| NumberFormat | 793.47 → 374.94 | 10.363 → 4.784 | 0.296 → 0.369 | 0.727 → 0.822 |
| DateTimeFormat | 791.56 → 373.72 | 10.363 → 4.882 | 0.372 → 0.432 | 0.844 → 0.933 |
| PluralRules | 791.95 → 378.25 | 10.363 → 4.784 | 0.259 → 0.325 | 0.649 → 0.743 |
| Collator | 794.28 → 308.36 | 10.363 → 3.777 | 0.371 → 0.429 | 0.730 → 0.812 |
| ListFormat | 799.74 → 195.59 | 10.363 → 2.361 | 0.268 → 0.324 | 0.693 → 0.760 |
| RelativeTimeFormat | 795.81 → 399.90 | 10.363 → 5.036 | 0.348 → 0.457 | 0.838 → 1.109 |
| Locale | 792.94 → 180.26 | 10.388 → 2.174 | 3.639 → 3.722 | 26.343 → 25.507 |
| supportedValuesOf | 788.37 → 166.57 | 10.378 → 1.996 | 2.502 → 2.468 | 16.438 → 14.602 |
| DisplayNames | 791.76 → 217.55 | 10.382 → 2.621 | 3.031 → 3.006 | 20.040 → 18.985 |
| Segmenter | 793.56 → 203.98 | 10.382 → 2.472 | 3.079 → 3.044 | 20.228 → 18.944 |
| DurationFormat | 796.19 → 385.08 | 10.390 → 4.863 | 3.777 → 4.004 | 27.895 → 27.309 |
| All probes in one process | 807.52 → 927.36 | 10.422 → 11.720 | 7.527 → 7.987 | 59.900 → 55.637 |

### Default compile threads

| Operation | Cold ms | Cold billion instructions | Warm ms | Warm million instructions |
| --- | ---: | ---: | ---: | ---: |
| NumberFormat | 116.24 → 125.29 | 10.548 → 4.968 | 0.321 → 0.391 | 0.717 → 0.826 |
| DateTimeFormat | 110.41 → 116.30 | 10.542 → 5.057 | 0.381 → 0.448 | 0.833 → 0.929 |
| PluralRules | 109.09 → 118.12 | 10.549 → 4.963 | 0.282 → 0.321 | 0.642 → 0.743 |
| Collator | 106.16 → 105.62 | 10.543 → 3.960 | 0.380 → 0.418 | 0.723 → 0.810 |
| ListFormat | 110.34 → 87.45 | 10.550 → 2.504 | 0.324 → 0.324 | 0.690 → 0.760 |
| RelativeTimeFormat | 113.66 → 137.76 | 10.550 → 5.233 | 0.340 → 0.465 | 0.828 → 1.114 |
| Locale | 118.68 → 80.28 | 10.571 → 2.311 | 3.974 → 4.060 | 26.406 → 25.586 |
| supportedValuesOf | 115.16 → 65.30 | 10.563 → 2.126 | 2.964 → 2.555 | 16.512 → 14.668 |
| DisplayNames | 116.52 → 95.65 | 10.563 → 2.777 | 3.350 → 3.275 | 20.107 → 19.051 |
| Segmenter | 114.43 → 84.52 | 10.571 → 2.627 | 3.148 → 3.200 | 20.283 → 19.023 |
| DurationFormat | 111.34 → 130.15 | 10.573 → 5.065 | 3.969 → 4.321 | 27.961 → 27.403 |
| All probes in one process | 118.61 → 347.02 | 10.608 → 12.204 | 7.805 → 8.043 | 59.996 → 55.719 |

## Anonymous memory

These are the median increases from just before the call to just after it,
in KiB of RssAnon. File-backed native code is outside these numbers.

| Operation | One worker cold | One worker warm | Default threads cold | Default threads warm |
| --- | ---: | ---: | ---: | ---: |
| NumberFormat | 24,300 → 17,548 | 96 → 104 | 137,252 → 81,972 | 88 → 96 |
| DateTimeFormat | 24,792 → 20,348 | 100 → 108 | 140,956 → 84,336 | 88 → 104 |
| PluralRules | 24,416 → 17,604 | 84 → 96 | 140,992 → 80,628 | 80 → 88 |
| Collator | 24,624 → 13,576 | 252 → 260 | 136,536 → 61,140 | 240 → 256 |
| ListFormat | 24,712 → 10,256 | 96 → 104 | 138,616 → 45,996 | 84 → 100 |
| RelativeTimeFormat | 22,256 → 17,320 | 104 → 112 | 142,912 → 81,396 | 92 → 108 |
| Locale | 24,548 → 9,416 | 1,400 → 1,336 | 136,672 → 46,656 | 1,636 → 1,588 |
| supportedValuesOf | 24,528 → 8,852 | 1,028 → 924 | 140,444 → 42,868 | 1,272 → 1,124 |
| DisplayNames | 24,700 → 14,732 | 1,192 → 1,088 | 139,132 → 51,280 | 1,400 → 1,344 |
| Segmenter | 24,692 → 9,828 | 1,204 → 1,104 | 135,284 → 49,864 | 1,444 → 1,328 |
| DurationFormat | 24,764 → 18,260 | 1,460 → 1,392 | 138,616 → 81,128 | 1,696 → 1,660 |
| All probes in one process | 25,164 → 22,236 | 2,248 → 2,272 | 142,056 → 129,084 | 2,544 → 2,516 |

Absolute decimal RssAnon after the call, in KiB.

- One worker, cold cache, 29,040 → 22,276.
- One worker, warm cache, 4,820 → 4,832.
- Default threads, cold cache, 142,096 → 86,804.
- Default threads, warm cache, 4,920 → 4,928.

Cold RssAnon fell on every probe, including the mixed workload. Warm
RssAnon exceeds the no-growth target by a few pages on several older
constructors. Each extra guest instance has its own host metadata despite
sharing the Wasm state. A prototype that reused the runtime's existing
dispatch table retained the extra pages. The opt-in native package removes
compilation latency and uses the same instance layout.

## Steady formatting

| Probe | Main instructions per call | Candidate | Delta |
| --- | ---: | ---: | ---: |
| decimal | 27,506 | 26,258 | -4.54% |
| percent | 28,157 | 26,926 | -4.37% |
| currency | 41,756 | 41,023 | -1.76% |
| unit | 42,497 | 41,775 | -1.70% |
| range | 100,715 | 101,516 | +0.80% |

The no-Intl presence probe used 35 alternating repetitions on CPU 2.
Empty-script instructions changed by +0.0030% and the shared page by
+0.0251%. Both are inside the 0.05% budget.

The eight existing Intl-parts probes also stayed within 2%. The steady
instruction changes were +0.00% for Locale, −0.03% for supportedValuesOf,
−0.75% for DisplayNames, +1.30% for graphemes, +1.56% for words, +0.34%
for sentences, −0.44% for long duration and +0.03% for digital duration.
The 500- and 5,000-digit currency `formatToParts` probes moved by +0.47%
and +0.32% respectively.

## Output parity

| Sweep | Byte-exact with main | Exact with Node 24.16.0 |
| --- | ---: | ---: |
| NumberFormat options | 462 / 462 | 446 / 462 |
| Other constructors | 375 / 375 | 208 / 375 |
| Currency, units and ranges | 336 / 336 | 324 / 336 |
| DurationFormat | 400 / 400 | 382 / 400 |

The Node output fixture starts each service independently in the CLI test.
The number-only case has a fresh private cache and checks that exactly
common and NumberFormat are instantiated and publish native artifacts.
The other cases check the exact components each first operation loads.

## Validation

The checks run one at a time in foreground scopes with timeouts and logs.
The candidate and its reference CLI were built with `scripts/agent-cargo.sh`.

| Check | Result |
| --- | --- |
| JS regressions, default | 902 passed |
| JS regressions, unoptimized | 902 passed |
| Rust library suite | 678 passed, 32 ignored |
| CLI suite | 29 passed |
| Interpreter corpus at threshold 2 with encode checks | 1,804 cases passed, 9,624 tier-up compiles |
| Interpreter corpus at threshold infinity with encode checks | 1,804 cases passed, zero tier-up compiles |
| `python3 scripts/agents.py check --path .` | Passed |
| CLI smoke with Cargo default features disabled | 15 fixtures passed, and the 11 first-use outputs matched the Node fixture |
| Native packages with Cargo default features disabled | External and embedded packages loaded both numeric components without compiling. The embedded CLI matched all 11 first-use outputs. |
| Fixture compared directly with pinned Node 24.16.0 | 11 exact outputs |
| Pinned Wasmtime archive replay | 265 files verified, including 70 overlay files |
| Performance gate against `894d700f` | 54 comparisons passed |

The worst Zoo score change was −1.12% on navier-stokes. The largest
compile-time increase was +0.87% on richards, and Wasm output sizes matched
for all seven measured programs. The gate used the 5% score, 15% compile
and 2% output-size budgets.

## Batched follow-up measurements

The reference is the supplied `main-894d700f-ferroscript` from the
`tiered-gap` worktree, copied unchanged into this worktree. The measured
batching binary was built at `f7b4db37` with the wrapper's default feature
set. Both binaries use the CLI's default heap. The first-use and RssAnon
tables use five alternating repetitions. One-worker runs pin CPU 2.
Default-thread cold runs keep the engine's normal 32 logical CPUs. The
warm-only follow-up samples the same native files without compiling
between measurements, including a run pinned to CPU 2.

The final batch removed both the wait for a separately compiled core and
the wait for additional named operations in a mixed unit. A native cache
hit maps one file and instantiates one module for the initial batch. An
earlier fused prototype inferred the initial set from Wasm stack frames
and ran 4% more default-thread warm decimal instructions than main.
Link-time hints removed those frame lookups. Cache misses now also run
outside the cache-hit stack frame.

The default host binary went from 131,927,152 to 132,092,936 bytes
(+165,784 bytes, or 161.9 KiB).

### Latency, instructions and anonymous memory

Each cell shows main → batching. The instruction counts subtract the
matching control script's instructions. Memory numbers are KiB from
RssAnon. The last memory column subtracts each process's own pre-call
reading before taking the median.

#### One pinned worker

| First call | Cold ms | Cold billion instructions | Warm ms | Warm million instructions |
| --- | ---: | ---: | ---: | ---: |
| decimal | 790.17 → 343.33 | 10.363 → 4.333 | 0.306 → 0.342 | 0.731 → 0.646 |
| locale | 790.41 → 176.59 | 10.388 → 2.122 | 3.730 → 3.893 | 26.351 → 25.324 |
| values | 797.94 → 165.37 | 10.379 → 1.981 | 2.554 → 2.597 | 16.444 → 14.428 |
| displayNames | 800.65 → 209.34 | 10.382 → 2.497 | 2.970 → 3.253 | 20.037 → 18.786 |
| segmenter | 801.01 → 198.33 | 10.382 → 2.393 | 2.967 → 3.170 | 20.230 → 18.767 |
| duration | 795.82 → 349.32 | 10.390 → 4.392 | 3.798 → 4.033 | 27.885 → 26.957 |
| dateTime | 792.31 → 351.90 | 10.363 → 4.570 | 0.386 → 0.402 | 0.840 → 0.748 |
| pluralRules | 808.37 → 342.78 | 10.363 → 4.333 | 0.266 → 0.309 | 0.649 → 0.569 |
| collator | 808.16 → 289.29 | 10.363 → 3.622 | 0.365 → 0.400 | 0.730 → 0.633 |
| list | 785.24 → 189.76 | 10.363 → 2.298 | 0.285 → 0.332 | 0.696 → 0.577 |
| relative | 792.81 → 357.57 | 10.363 → 4.499 | 0.361 → 0.423 | 0.837 → 0.760 |
| mixed | 799.12 → 793.62 | 10.422 → 10.197 | 7.648 → 7.406 | 59.907 → 53.817 |
| decimalConstruct | 803.95 → 351.34 | 10.363 → 4.333 | 0.290 → 0.343 | 0.678 → 0.601 |
| localeFactory | 802.22 → 177.96 | 10.386 → 2.120 | 3.386 → 3.394 | 23.646 → 22.634 |
| valuesFactory | 804.15 → 167.37 | 10.378 → 1.981 | 2.508 → 2.569 | 16.077 → 14.068 |
| displayNamesFactory | 800.11 → 208.11 | 10.381 → 2.496 | 3.029 → 2.954 | 18.540 → 17.293 |
| segmenterFactory | 815.66 → 198.81 | 10.381 → 2.391 | 3.060 → 3.048 | 18.964 → 17.514 |
| durationFactory | 814.01 → 358.10 | 10.387 → 4.389 | 3.504 → 3.538 | 24.478 → 23.566 |

| First call | Cold RssAnon | Warm RssAnon | Warm first-use increase |
| --- | ---: | ---: | ---: |
| decimal | 29,072 → 19,804 | 4,832 → 4,828 | 96 → 92 |
| locale | 26,660 → 13,744 | 6,104 → 6,064 | 1,388 → 1,340 |
| values | 26,420 → 13,568 | 5,756 → 5,636 | 1,024 → 912 |
| displayNames | 28,032 → 17,476 | 5,928 → 5,812 | 1,204 → 1,080 |
| segmenter | 26,528 → 13,992 | 5,948 → 5,844 | 1,212 → 1,108 |
| duration | 26,860 → 19,976 | 6,184 → 6,124 | 1,456 → 1,392 |
| dateTime | 26,568 → 18,808 | 4,836 → 4,840 | 100 → 104 |
| pluralRules | 27,888 → 19,796 | 4,812 → 4,808 | 84 → 88 |
| collator | 29,376 → 18,000 | 4,992 → 4,988 | 252 → 252 |
| list | 26,692 → 13,684 | 4,832 → 4,828 | 96 → 100 |
| relative | 26,852 → 19,860 | 4,836 → 4,840 | 104 → 104 |
| mixed | 27,208 → 27,336 | 6,992 → 6,868 | 2,248 → 2,128 |

#### Default compile threads

| First call | Cold ms | Cold billion instructions | Warm ms | Warm million instructions |
| --- | ---: | ---: | ---: | ---: |
| decimal | 109.64 → 83.84 | 10.548 → 4.486 | 0.350 → 0.322 | 0.724 → 0.648 |
| locale | 116.84 → 67.02 | 10.567 → 2.243 | 3.933 → 3.749 | 26.407 → 25.405 |
| values | 113.91 → 62.04 | 10.560 → 2.093 | 2.918 → 2.624 | 16.502 → 14.504 |
| displayNames | 114.89 → 71.60 | 10.562 → 2.626 | 3.233 → 3.473 | 20.106 → 18.874 |
| segmenter | 116.56 → 68.84 | 10.570 → 2.519 | 3.332 → 3.250 | 20.279 → 18.847 |
| duration | 113.92 → 87.46 | 10.581 → 4.546 | 4.116 → 4.051 | 27.960 → 27.040 |
| dateTime | 114.15 → 92.13 | 10.547 → 4.717 | 0.446 → 0.404 | 0.830 → 0.745 |
| pluralRules | 108.92 → 86.24 | 10.547 → 4.487 | 0.331 → 0.293 | 0.640 → 0.565 |
| collator | 108.81 → 75.41 | 10.542 → 3.758 | 0.432 → 0.371 | 0.726 → 0.637 |
| list | 106.10 → 63.00 | 10.544 → 2.420 | 0.316 → 0.236 | 0.688 → 0.573 |
| relative | 108.71 → 81.01 | 10.543 → 4.655 | 0.391 → 0.345 | 0.829 → 0.753 |
| mixed | 119.34 → 112.45 | 10.607 → 10.389 | 8.088 → 7.512 | 59.995 → 53.926 |
| decimalConstruct | 108.42 → 81.67 | 10.546 → 4.480 | 0.321 → 0.268 | 0.665 → 0.592 |
| localeFactory | 117.24 → 65.49 | 10.571 → 2.241 | 3.449 → 3.458 | 23.705 → 22.703 |
| valuesFactory | 109.67 → 61.99 | 10.557 → 2.095 | 2.556 → 2.387 | 16.143 → 14.130 |
| displayNamesFactory | 108.78 → 69.51 | 10.561 → 2.623 | 2.852 → 2.747 | 18.596 → 17.392 |
| segmenterFactory | 110.75 → 65.19 | 10.564 → 2.512 | 2.995 → 2.893 | 19.032 → 17.585 |
| durationFactory | 113.41 → 85.37 | 10.570 → 4.539 | 3.434 → 3.609 | 24.562 → 23.651 |

| First call | Cold RssAnon | Warm RssAnon | Warm first-use increase |
| --- | ---: | ---: | ---: |
| decimal | 141,676 → 74,040 | 4,920 → 4,920 | 88 → 88 |
| locale | 145,872 → 52,592 | 6,476 → 6,404 | 1,644 → 1,580 |
| values | 149,208 → 48,984 | 6,096 → 5,948 | 1,260 → 1,120 |
| displayNames | 146,144 → 57,044 | 6,232 → 6,184 | 1,404 → 1,368 |
| segmenter | 144,400 → 52,592 | 6,264 → 6,180 | 1,436 → 1,344 |
| duration | 145,976 → 79,536 | 6,524 → 6,484 | 1,692 → 1,652 |
| dateTime | 140,708 → 83,412 | 4,916 → 4,928 | 88 → 92 |
| pluralRules | 137,712 → 78,440 | 4,904 → 4,916 | 80 → 80 |
| collator | 146,284 → 68,052 | 5,064 → 5,088 | 240 → 252 |
| list | 144,652 → 52,216 | 4,916 → 4,912 | 84 → 88 |
| relative | 141,336 → 79,740 | 4,920 → 4,920 | 92 → 92 |
| mixed | 141,836 → 141,868 | 7,396 → 7,256 | 2,548 → 2,416 |

All 18 default-thread cold medians fell. The mixed cold paired median
fell by 3.9 ms. The independent mixed medians were 119.3 and 112.5 ms.
Across the five pairs, cold decimal calls completed in 83–85 ms with
the batch and 109–117 ms on main. Cold decimal instructions fell by
58.2% on one worker and 57.5% with default threads. Warm first-use
instructions fell on all 18 probes at both settings. Warm wall-clock
times varied between runs. For example, pinned warm decimal moved from
0.306 to 0.342 ms in this run and from 0.310 to 0.289 ms in the preceding
seven-pair run with the earlier loader. The pinned presence probe
measured −0.002% for an empty script and −0.025% for the shared page.

The strict warm RssAnon target remains open. Default-thread decimal ends
at 4,920 KiB in both builds. The mixed footprint falls by 140 KiB warm
with default threads. DateTimeFormat and ListFormat increase by 4 KiB
more during first use. Default-thread Collator increases by 12 KiB more
during first use and ends 24 KiB above main. The experiment that reused
the locale callback and used a sparse module cache retained 8 KiB more
than main after one-worker decimal and DateTimeFormat first use and
16 KiB more after default-thread Collator first use. Moving the compiler
state off the cache-hit stack did not erase the page differences.

### Warm cache in isolation

In 21 warm-only repetitions at each affinity, every median wall time
fell. The default-affinity runs leave the engine's thread settings
alone. The CPU 2 runs control which core the cached execution uses.
An `openat` trace of warm decimal observed one Intl native-file open
on main, two in the first split and one in the batched build.

| Warm-only probe | CPU 2 wall ms | Default affinity wall ms | Default affinity million instructions |
| --- | ---: | ---: | ---: |
| decimal | 0.284 → 0.271 | 0.293 → 0.277 | 0.722 → 0.647 |
| locale | 3.497 → 3.428 | 3.612 → 3.595 | 26.412 → 25.405 |
| values | 2.445 → 2.335 | 2.531 → 2.416 | 16.513 → 14.500 |
| displayNames | 2.921 → 2.840 | 3.080 → 2.972 | 20.107 → 18.879 |
| segmenter | 2.923 → 2.806 | 3.046 → 2.917 | 20.288 → 18.842 |
| duration | 3.691 → 3.638 | 3.882 → 3.840 | 27.964 → 27.041 |
| dateTime | 0.344 → 0.327 | 0.349 → 0.339 | 0.837 → 0.749 |
| pluralRules | 0.251 → 0.237 | 0.257 → 0.239 | 0.645 → 0.571 |
| collator | 0.374 → 0.326 | 0.355 → 0.336 | 0.725 → 0.635 |
| list | 0.282 → 0.240 | 0.261 → 0.236 | 0.690 → 0.575 |
| relative | 0.375 → 0.312 | 0.329 → 0.318 | 0.833 → 0.756 |
| mixed | 7.266 → 6.955 | 7.524 → 7.222 | 59.999 → 53.930 |
| decimalConstruct | 0.293 → 0.273 | 0.262 → 0.246 | 0.671 → 0.595 |
| localeFactory | 3.228 → 3.190 | 3.275 → 3.197 | 23.706 → 22.701 |
| valuesFactory | 2.470 → 2.324 | 2.454 → 2.330 | 16.148 → 14.129 |
| displayNamesFactory | 2.773 → 2.735 | 2.728 → 2.720 | 18.604 → 17.389 |
| segmenterFactory | 2.783 → 2.703 | 2.837 → 2.701 | 19.029 → 17.584 |
| durationFactory | 3.333 → 3.284 | 3.453 → 3.442 | 24.559 → 23.647 |

### Guest optimization level

The O2 release image rebuilt byte for byte. O3 used the same guest source,
toolchain, link options and host code. Steady values are instructions per
call on CPU 2. The ordinary probes derive their slope from 1,000 and
10,000 calls with warm code. The long currency parts probes subtract the
matching zero-call process and divide by five.

| Steady probe | Main | O2 | O3 | O2 change from main | O2 change from O3 |
| --- | ---: | ---: | ---: | ---: | ---: |
| decimal | 27,505.0 | 25,994.5 | 26,053.6 | -5.49% | -0.23% |
| percent | 28,157.0 | 26,649.3 | 26,709.6 | -5.35% | -0.23% |
| currency | 41,756.0 | 40,229.1 | 40,313.5 | -3.66% | -0.21% |
| unit | 42,497.3 | 40,955.2 | 41,055.0 | -3.63% | -0.24% |
| range | 100,715.4 | 97,447.0 | 97,656.1 | -3.25% | -0.21% |
| byte | 42,321.6 | 40,807.4 | 40,889.6 | -3.58% | -0.20% |
| compound | 43,282.7 | 41,783.0 | 41,856.3 | -3.46% | -0.18% |
| locale | 10,472.3 | 10,470.8 | 10,469.0 | -0.01% | +0.02% |
| values | 31,211.8 | 31,207.5 | 31,207.9 | -0.01% | -0.00% |
| displayNames | 29,400.5 | 29,074.0 | 29,080.4 | -1.11% | -0.02% |
| grapheme | 135,378.8 | 132,991.9 | 135,300.5 | -1.76% | -1.71% |
| word | 169,518.0 | 169,612.7 | 167,061.7 | +0.06% | +1.53% |
| sentence | 88,816.5 | 88,699.7 | 88,892.2 | -0.13% | -0.22% |
| duration | 332,739.5 | 327,629.8 | 327,271.5 | -1.54% | +0.11% |
| digital | 254,090.9 | 253,292.3 | 251,389.7 | -0.31% | +0.76% |
| 500-digit currency parts | 8,184,432.4 | 8,197,950.4 | 8,199,734.0 | +0.17% | -0.02% |
| 5000-digit currency parts | 122,065,971.6 | 122,238,421.4 | 122,232,307.2 | +0.14% | +0.01% |

The earlier word-segmentation regression is down to +0.06% against
main. The largest increase against main is +0.17% for 500-digit currency
parts. O3 lowers word cost by about 1.5% relative to O2, while O2 lowers
grapheme cost by about 1.7% relative to O3 and lowers every ordinary
numeric probe. The large currency probes have essentially the same
cost at either level. O3 grows the guest image from 744,005 to 763,556
bytes and adds 19,680 bytes to the CLI relative to O2.

O3 raises cold decimal work from 4.333 to 4.496 billion instructions
on one worker and from 4.485 to 4.649 billion with default threads.
Cold mixed work rises from 10.386 to 10.664 billion instructions with
default threads. Warm DateTimeFormat and Collator also retain 8 KiB more
than main at O3. The recommended build uses the batched loader and
`opt-level = 2`. This keeps the cold gain, the smaller image, and the
lower numeric and grapheme costs.

### Compiler breakdown

The batch compiles 338 Wasm bodies in 303,348 bytes for NumberFormat
and PluralRules. That count includes 219 common bodies, 118 numeric or
plural bodies, and the dispatcher. The underlying full guest has 613
bodies in 744,005 bytes. Instrumenting a diagnostic copy counted 27
bodies for the default numbering-system query, 54 for the first decimal
format, and 57 across the two. The repeat format entered 37 bodies.
Construction fetched an 18-byte payload and the first format fetched
20 bytes. The repeat fetched no payload.

The independent compiler diagnostic used three ordinary samples for
each layout. Full validation is a separate control. In the live
compiler, function validation runs during translation. Times are
milliseconds.

| Workers | Guest | Wasm bytes | Validation ms | Total compile ms | Decode ms | Functions ms | Link and emit ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One | Main guest | 760,467 | 15.512 | 781.173 | 0.889 | 777.023 | 3.393 |
| One | Number batch | 303,348 | 6.162 | 335.855 | 0.449 | 334.005 | 1.343 |
| One | Full batch | 744,005 | 15.065 | 766.575 | 0.907 | 762.022 | 3.575 |
| Default | Main guest | 760,467 | 2.641 | 109.913 | 0.992 | 103.716 | 5.107 |
| Default | Number batch | 303,348 | 2.090 | 78.108 | 0.496 | 75.640 | 2.189 |
| Default | Full batch | 744,005 | 2.493 | 100.790 | 0.999 | 95.274 | 4.507 |

The instrumented size-class sample counts Wasm bodies and reports the
sum of validation and translation time plus native code generation in
serial worker-ms. Inlining can trigger retranslation. The ordinary
function-pipeline measurement includes other compiler work too.

| Wasm body bytes | Main functions | Number batch functions | Full batch functions | Main serial compile ms | Number serial compile ms | Full serial compile ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| <64 | 47 | 46 | 46 | 6.19 | 3.54 | 3.60 |
| 64–255 | 143 | 101 | 150 | 35.94 | 29.66 | 38.10 |
| 256–1023 | 261 | 137 | 268 | 168.18 | 97.59 | 171.12 |
| 1024–4095 | 120 | 43 | 120 | 241.14 | 94.99 | 241.79 |
| >=4096 | 29 | 11 | 29 | 319.35 | 94.63 | 279.10 |

### Loader stages and computed names

The diagnostic loader timings below are milliseconds. Module work
includes any private cache lookup, Wasm projection, compilation and
publication on a miss. Publication includes the final read-only map of
native code. Warm module time is the lookup and map. These diagnostics
have their own timing overhead. The uninstrumented tables above measure
the user-visible interval. The separate host decoder probes earlier in
this document measured the same ICU payloads used by the batched guest.

| Workers and probe | Cold compile | Cold projection | Cold publication | Cold instantiation | Warm module work | Warm instantiation |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One, decimal | 779.7 → 332.9 | 0 → 4.3 | — → 0.4 | 0.077 → 0.080 | 0.097 → 0.095 | 0.042 → 0.044 |
| One, mixed | 767.1 → 765.2 | 0 → 0 | — → 0.4 | 0.085 → 0.074 | 0.106 → 0.101 | 0.047 → 0.040 |
| Default, decimal | 103.3 → 73.8 | 0 → 4.6 | — → 0.3 | 0.076 → 0.077 | 0.110 → 0.095 | 0.048 → 0.044 |
| Default, mixed | 105.0 → 98.6 | 0 → 0 | — → 0.4 | 0.077 → 0.074 | 0.110 → 0.114 | 0.056 → 0.043 |

A dash in the original publication column means the reference timer did
not isolate publication. Its total module time minus compilation was
approximately half a millisecond, including lookup and publication.
In the diagnostic default-thread decimal run, the remaining cold
JS handling, host calls, locale decoding and formatting account for
0.187 → 0.171 ms outside the loader and instantiation.

Warm JavaScript factory intervals after subtracting the module and
instantiation timers follow. They include retrieving the factory source
and creating the JS constructor or function.

| Factory | One pinned worker ms | Default threads ms |
| --- | ---: | ---: |
| Locale | 4.055 → 4.099 | 4.227 → 4.225 |
| supportedValuesOf | 2.996 → 2.937 | 3.164 → 3.085 |
| DisplayNames | 3.278 → 3.276 | 3.621 → 3.448 |
| Segmenter | 3.405 → 3.497 | 3.620 → 3.515 |
| DurationFormat | 3.890 → 3.989 | 4.114 → 4.101 |

A second mixed probe computes every constructor key so none of the
families are known together up front. On default threads its cold time
goes from 112.1 to 308.0 ms and its cold work goes from 10.605 to 11.943
billion instructions. Warm time goes from 7.385 to 7.872 ms, with
60.018 → 55.572 million instructions. The extra module loads still
matter for this workload. Compiling a whole guest whenever names are
unknown would also give up the number-only cold gain for callers that
reach NumberFormat through an alias.

The existing exact-target package opt-in can cover that case without JIT.
Its Intl artifact is one 1,868,760-byte file. With the package available
and no private Intl native cache entry, computed mixed completed in
7.213 ms and 53.972 million instructions. Decimal completed in 0.315 ms
and 0.758 million instructions. A compatible package maps the whole
guest. The ordinary number-only build keeps the smaller batch and
lower warm instruction cost. The supplied package is optional through
`FERROSCRIPT_PRECOMPILED_DIR` or the existing
`embed-precompiled-runtimes` Cargo feature. The batched loader itself
requires no additional Cargo feature.

The native package also narrows the default-thread Collator first-use
increase from 12 KiB over main to 4 KiB over main. DateTimeFormat and
ListFormat still increase by 4 KiB more than main. A warm `smaps`
comparison attributes the additional DateTimeFormat page to an 8 MiB
anonymous mapping. The other touched mapping sizes showed the same
anonymous increments for that probe. The tested layout and profile
changes still leave the strict warm-memory target open.

### Revalidation

| Check | Result |
| --- | --- |
| Standalone JS regressions, default options | 902 passed in one run |
| Library suite | 678 passed, 32 ignored |
| CLI suite | 29 passed |
| Node first-use fixture | Exact output, including a computed constructor after NumberFormat |
| Intl sweeps | All 1,573 records byte-exact with main |
| CLI with default Cargo features disabled | 15 smoke fixtures and the exact Node first-use fixture passed |
| Agents check | Passed |
| Performance gate against the supplied binary | 54 of 54 comparisons passed |

The first library run found a package test that still expected one file
per component. The updated test verifies the whole guest's dispatch
export and exact-target identity, including rejection of the
incompatible engine. The full library rerun passed. The CLI checks
one initial batch for decimal and for each first-used service, one
batch shared by two linked scripts, and a single late load for a
computed Collator name.

Splay had the largest Zoo score drop, −4.33%. The largest compile-time
increase was +1.12% on raytrace. All seven Wasm output sizes matched.
