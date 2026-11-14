# Compression streams

`CompressionStream` and `DecompressionStream` implement the
[Compression Standard](https://compression.spec.whatwg.org/), checked on
2026-11-14 (living standard dated 2026-10-19). Both support `deflate`,
`deflate-raw`, `gzip`, and `brotli`. Brotli is now in the standard and is
also supported by the specified Node 24.16.0 oracle.

Both classes use native lazy constructor/prototype shells and original
JavaScript state-machine glue compiled ahead of time into the shared runtime
(`src/web_compression.js`). This is small class/Streams integration, so a
prelude avoids duplicating the existing Streams state machines in Wasm.
BufferSource validation, live view bounds, input preparation, output wrapping
and bulk transfers execute in Wasm. The compression algorithms execute in the
engine's own Rust host (`src/web_compression_host.rs`), using maintained pure
Rust libraries. No third-party implementation source or reference data is
copied into the prelude, and no source is evaluated at program startup.

Constructors require one argument, perform Web IDL enum string conversion
once, reject unsupported formats, and support subclasses. Conversion precedes
reading newTarget.prototype; a non-object prototype falls back to the
interface prototype of newTarget's realm, per Web IDL. The two enumerable
branded getters return stable `readable` and `writable` streams. Output is
nonempty Uint8Array chunks with independent exact-length backing buffers.
All public constructors, getters and lazy global accessors stringify through
the existing native-function path. Reading a constructor creates its shell;
algorithms initialize on first instance construction. Native contexts wait
until a nonempty transform or close.
Assignment or defineProperty replaces either writable/configurable global.
Internal construction, enqueue and promise reactions use captured intrinsics,
including when a program replaces public classes or prototype methods.

## Selection and embedding

`JavascriptOptions.web_compression: Option<bool>` selects Script on / Browser
off when None; Some overrides that default. Test262 always omits the group.
`web_streams` is required; codecs and Fetch are independent. The engine Cargo
feature `web-compression`, on by default, owns both Rust dependencies. Without
that feature, the API and its host imports are absent even with Some(true).
Build using `--no-default-features` (and explicitly enable any other wanted
features) to remove the dependencies. Options and Cargo capability occupy bits
41–43 of the shared u64 identity; runtime, unit, lazy and precompiled identities
all include them. Rebuild precompiled runtimes after this update.

`embedding::link` and `embedding::link_page` register the engine's host
functions, as does the CLI host. A Rust embedder needs no adapter JavaScript,
custom callbacks or compression registry. See the precise ABI in
[host-contract.md](host-contract.md#compression-streams).

Wasm has no optional imports: a custom host either supplies the enabled ABI
(including a null capability answer for an unavailable backend), or builds
with `web_compression: Some(false)` so neither imports nor API are emitted.
A null capability answer omits both globals without creating a constructor.
There is no optional JavaScript hook: the engine can do all of this itself.

## Formats, errors and ownership

Deflate verifies the zlib header and Adler-32, rejects FDICT dictionaries,
and accepts exactly one stream. Raw deflate accepts exactly one final block.
Gzip parses RFC1952 framing incrementally, checks method/reserved bits,
optional header CRC, data CRC32 and ISIZE, and rejects additional members or
trailing bytes. Optional extra/name/comment fields are discarded as they
arrive, without retaining header strings. Invalid input errors both sides
with TypeError during transform; incomplete input errors at flush/close.
Trailing input errors after enqueuing any output already produced, as required
by the standard. Compression flush finishes the algorithm and emits the
format trailer. Brotli uses RFC7932 strict decoding: the experimental large
window extension is excluded. Encoder choices are implementation-defined:
flate2 uses its default level; Brotli uses quality 5 and a 20-bit window.

Each context is an opaque externref, reachable only through private stream
algorithm state. No numeric IDs, host registry, global JavaScript map, or
owned GC roots keep a stream alive. Completion, cancellation and errors
release the context eagerly; dropping an unfinished stream lets Wasmtime's
collector drop it. Handles belong to one store, are type-checked in the
host and cannot be forged or reused by JavaScript. Closed handles are inert.
There is a quota of 256 active native codec contexts per store; context creation
collects unreachable wrappers at most once per 16 creations when at least 16
contexts remain (and retries collection at quota exhaustion), accounting
for workspaces outside the Wasm heap. Exhaustion throws TypeError.

A host call consumes at most 64 KiB input and produces at most 64 KiB output.
An unused instance stores an immediate format/mode descriptor in its private
Wasm record, without a native context or quota allocation. This avoids pending
Streams start jobs exhausting the quota during constructor-only loops. Native
context creation waits until a nonempty transform or close; codec state
and its 64 KiB output workspace are allocated only when input or close
needs them. An active context retains that workspace and the codec's bounded window /
working state. GC-backed input is copied in bulk into an at-most-64-KiB
transient host vector; linear input is borrowed directly during the call. Nonempty GC-backed
pieces allocate that temporary vector per call. If output fills before all
supplied input is consumed, the remaining range is copied again on the next
call; this is a bounded recurring copy cost, not retained input history.
A decoder releases its window and output workspace as soon as the checked
end is reached, retaining only the trailing-input guard until close.
Each transform first completes its input chunk and collects output pieces
in a private guest list; only then are they enqueued. The list is absent
when no output is produced and adds references, without copying payloads.
This ordering prevents an observable read-result then getter from mutating
unprocessed input, and drops all output from a chunk that fails validation
before enqueue. Trailing-input and truncated-flush errors instead enqueue
their produced output first, as the standard requires.
Output is copied once in bulk into an exact-size GC byte array, then wrapped
without another payload copy. No host output queue or input history grows
with a slow reader. The guest retains the current source storage until its
transform finishes, and the standard TransformStream queue may retain the
expanded output of that entire input chunk. Backpressure blocks subsequent
transforms; it is not a hard limit on one input's expansion or on a caller
that queues arbitrarily many writes. Small source views can retain their
backing allocation during a write. External backing snapshots only the requested range. A subview over wide
backing snapshots only its range instead of materializing the whole owner;
a full wide view retains the existing one-time materialization fallback.
Those snapshots remain copy costs. The measured Rust layouts are Context 208
bytes (including its 120-byte codec enum), Mutex<Option<Context>> 216 bytes,
and the store quota's two counters 16 bytes, excluding Arc/allocator/Wasmtime
headers. No codec window, match table or output payload is allocated for a
never-written context. A strict Brotli decoder's history can grow to 16 MiB;
the encoder's selected history is 1 MiB; deflate histories are 32 KiB. Codec
match/entropy tables are additional format-bounded working state, measured
below. Ring growth briefly holds old and new histories together (up to 8 +
16 MiB for a maximum-window decoder), so retained history alone is not peak
memory. There is no compression-ratio or guest-output byte cap.
Empty output uses an immediate i31 sentinel, avoiding a GC array and allocator
metadata for each buffered input chunk.

## Dependencies and review

Normal crates.io packages are used, matching existing registry dependencies
such as sha2/zstd; no crate sources were copied into vendor/. The approved
online exception used cargo add for the two direct dependency changes and
cargo fetch, then returned to the locked/offline build wrapper. Both direct
dependencies have default features disabled. No C backend or FFI is selected.

| Crate | Locked version | Licence | Purpose / selected features |
| --- | --- | --- | --- |
| flate2 | 1.1.11 | MIT OR Apache-2.0 | Deflate, gzip CRC, zlib; rust_backend |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 | Safe Rust deflate implementation; via flate2 |
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | Adler-32 |
| simd-adler32 | 0.3.10 | MIT | SIMD Adler-32 |
| brotli | 9.1.1 | BSD-3-Clause AND MIT | RFC7932 encoder; std |
| brotli-decompressor | 6.3.1 | BSD-3-Clause/MIT | RFC7932 decoder; std via brotli, FFI off |
| alloc-no-stdlib | 3.0.0 | BSD-3-Clause | Brotli allocator traits |
| alloc-stdlib | 0.3.0 | BSD-3-Clause | Safe Rust heap allocation |
| crc32fast | 1.5.3 | MIT OR Apache-2.0 | CRC32; already in the lockfile |

RustSec advisory-db was checked at tree
`4ef2df8e806a65e2f1ecc14f56f51249062b23d6`
([per-crate review](web-compress/advisories.json)). Its complete tree contains no
advisory directory for any crate in the table (nor existing cfg-if 1.0.5).
No applicable unpatched advisory was found; this is an advisory database
check, not a claim that the libraries have no bugs. Direct dependency
features exclude Brotli FFI, multithreading and custom dictionaries. Runtime
strict decoding disables the non-RFC large-window extension. The only added
transitive default is miniz_oxide's with-alloc, required for
owned codec workspaces; its simd feature is selected by flate2. Brotli's
transitive std support is selected explicitly through brotli/std. The small
allocator crates have no default feature set. Adler helpers have defaults off.

## Validation and measurements

The original `tests/js/web-compression.js` has expected stdout generated by
Node 24.16.0 at the requested Nix path. It passes native, threshold-2 tiered
and interpreter-only modes, including optional gzip fields / header CRC and
replacement of public globals and Promise/Array primordials. Focused library
checks cover option/dependency exclusion, zero context allocation on global
reads, and eager close/error/cancel plus collection of abandoned contexts. The
stress probe creates 1,024 idle instances without a native quota, and 1,024
written-then-abandoned streams that all release on collection.

Public WPT revision `22232ef534ec4ae24fd3e8697b5024e7771de7e4` is fetched
only into target/. The original small runner reuses the Streams shim. The
full browser-free selection reports **318 passes, one failure**, across
19 files. The sole failure is the tentative non-RFC7932 large-window Brotli
extension, which both this implementation and Node reject. Node passes
316 cases in the same adapter; its two detachment cases abort in a native
zlib bounds assertion (recorded separately, then skipped for the repeat).
The adapter exposes pako's CommonJS export when running under Node. Only the
full WebIDL harness is skipped; the two media-resource files run
with static Responses loaded from fetched target/ resources. Test
adapters supply deterministic random data, direct SharedArrayBuffer creation,
and structuredClone-based detachment; these are harness accommodations, not
claims of Crypto or WebAssembly.Memory APIs. No external source/data is
committed. Final checks and performance measurements follow below.

### Running presence table

Baseline executable was built in this worktree from exact `a7789ecf`, before
edits, and saved under target/web-compress/baseline/. Warm visits alternate
seven times on CPU 16, tiered mode/default threshold, using the shared
page.js and separate caches. Compilation is excluded. RssAnon is sampled
every 0.2 ms and is a lower bound. All median major-fault counts are zero.
The initial row already meets the +0.2% instruction budget.

| Group | Runtime Wasm bytes | Native text bytes | Page instructions | Page faults | Peak RssAnon KiB | Empty live heap bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline a7789ecf | 2,177,573 | 10,334,208 | 144,035,712 | 5,106 | 18,344 | 376,568 |
| Compression + Decompression streams | 2,189,224 | 10,424,320 | 144,162,124 (+0.0878%) | 5,021 | 18,140 | 379,312 |
| Lookup cleanup (interim) | 2,189,158 | 10,424,320 | 144,145,356 (+0.0787%) | 5,021 | 18,108 | 379,312 |
| Constructor cleanup (before main update) | 2,188,952 | 10,416,128 | 144,124,189 (+0.0601%) | 5,007 | 18,128 | 379,312 |
| Baseline a7789ecf (final paired run) | 2,177,573 | 10,334,208 | 144,037,273 | 5,087 | 18,404 | 376,568 |
| Lazy contexts + Fetch main 675ad2bc | 2,189,645 | 10,416,128 | 144,133,710 (+0.0670%) | 5,012 | 18,132 | 378,544 |
| Baseline a7789ecf (after Console paired run) | 2,177,573 | 10,334,208 | 144,074,460 | 5,067 | 18,416 | 376,568 |
| Final + Console main de890303 | 2,199,956 | 10,481,664 | 144,131,432 (+0.0395%) | 4,929 | 18,124 | 382,728 |

Before the Console integration, the group adds **12,072 Wasm bytes,
81,920 native text bytes and one
canonical function signature**, reusing every existing struct/array type and
the existing create-handle signature. Signature-only unit views preserve
this layout. Cleanup shares the input-preparation function signature, removes
unused roots and per-lookup format wrappers, and avoids empty output arrays.
That paired baseline measured 144,037,273 instructions, 5,087 faults and
18,404 KiB sampled RssAnon. The increase is 96,437 instructions (+0.0670%),
below the +0.2% budget. Small RSS/fault differences are measurement variation,
not evidence of an inclusion-memory saving. An exact census instantiating
the saved CLI Wasm and empty-script units measured the table's live heap
values (+1,976 bytes). That row also includes the origin/main Fetch
header-policy update; the preceding isolated compression row measured
+11,379 Wasm bytes and +0.0601% instructions before that integration.
Disabled builds remove host imports as well as guest
functions; an explicit feature-disabled build/run and dependency tree check
pass. Raw samples: [initial](web-compress/presence-initial.json),
[lookup cleanup](web-compress/presence-final.json),
[constructor cleanup](web-compress/presence-complete.json),
[before Console integration](web-compress/presence-final-code.json),
[after Console integration](web-compress/presence-console.json),
[conformance](web-compress/conformance.json).

The requested final fetch/merge then brought in Console from origin/main
`de890303`. Its final paired run adds 22,383 Wasm bytes, 147,456 native text
bytes, 56,972 page instructions (+0.0395%) and 6,160 empty live heap bytes
relative to the original baseline. These combined costs include both main
updates; compression still adds exactly one canonical type (1,022 disabled,
1,023 enabled). The exact empty-script census was repeated against the final
CLI artifacts. The earlier rows retain compression's measured cost separately.

Rust host code is additional fixed code, outside the serialized runtime's
native text column. The CLI ELF .text grows from 64,761,344 to 65,439,184 bytes
(+677,840); .rodata grows from 17,543,316 to 18,260,244 bytes
(+716,928). These include Rust codec code, dictionary/static data and
runtime-generation code; they are not per-stream resident allocations. The
final Console-integrated ELF has .text 66,249,392 and .rodata 18,250,900 bytes;
this additional fixed cost includes main's changes too. The
embedding state adds one pointer-sized optional quota field per store;
the quota is allocated only on first nonempty transform or close.

### Host allocation census

The isolated ignored `live_workspaces` probe runs with glibc's System allocator
and samples allocated bytes after each codec call, with 1 and 8 active streams.
Input and fixture preparation, fixed Context/type/root headers, and guest output
are excluded. These are dynamic native bytes including the 64-KiB output
workspace, not resident-memory measurements or peaks inside a single call.

| Active state | One stream, dynamic bytes | Eight streams, dynamic bytes |
| --- | ---: | ---: |
| Deflate/raw/gzip encoder, text or random | 384,976 | 3,079,808 |
| Deflate/raw/gzip decoder, text or random | 108,864 | 870,912 |
| Brotli encoder, text or random | 6,199,664 | 49,597,312 |
| Brotli decoder, text | 1,126,960 | 9,017,360 |
| Brotli decoder, random | 1,118,304 | 8,946,432 |
| Brotli maximum 24-bit window decoder, text | 16,855,600 | 134,846,112 |
| Brotli maximum 24-bit window decoder, random | 16,846,944 | 134,775,712 |

Ordinary cases process 1 MiB without closing, retaining live workspaces.
The maximum-window decoder receives an external-style RFC7932 stream with
17 MiB plaintext and lgwin=24; engine encoding remains lgwin=20. The last
compressed byte is withheld to keep each decoder active. Scaling is close
to eightfold; no host input/output backlog is retained. Ring/table growth
can temporarily exceed the call-boundary samples. The end-to-end RSS census
below also counts guest heap, retained allocator capacity, mappings and
process overhead. [Raw native samples](web-compress/host-memory.json).

Cross-engine byte interoperability passes 16/16 cases: each format, text/random,
and both engine-to-Node and Node-to-engine directions, using 1-KiB source
chunks. [Interoperability records](web-compress/interop.json).

### Throughput and resident memory

The [complete matrix](web-compress/measurements.md) contains 1/64-MiB
compression, decompression, both pipeThrough directions, 1-KiB chunk overhead,
output sizes and resident-memory results for every format and data kind.
There are 417 64-KiB samples (11 noisy cases repeated), 108 1-KiB samples
(four cases repeated), and 288 resident-memory samples. Three runs are the
minimum; selected noisy cases have six. Instructions are N-minus-zero medians;
throughput is the best warm run and remains approximate on this shared host.
The native allocation census is separate from process RSS and retained capacity.

For 64-MiB incompressible gzip, Ferroscript / Node measure **53.6 / 58.9 MiB/s**
and **288.0 / 156.6 instructions/input byte** for compression; decompression
is **4,094.4 / 487.4 MiB/s** and **2.0 / 9.5 instructions/compressed byte**.
For repeating text, gzip compression is 825.7 / 378.0 MiB/s and 31.3 / 50.9
instructions/input byte. These are whole Streams workloads, not isolated
library measurements. They do not establish which internal component explains
the encoding gap on incompressible input.

The 1-KiB source/writer overhead is about 46.5–47.5 thousand additional
instructions/chunk for compression, versus Node's 33.5–37.8 thousand. Random
decompression adds 73.9–74.4 thousand versus 48.6–49.7 thousand. These include
producer views, Streams/promise dispatch, metadata/copies, crossings and codec
chunking effects. Some Node text-decode differences remain unresolved because
only three additional compressed input chunks are involved and sample ranges
overlap; the matrix marks those estimates rather than treating a negative
point estimate as negative intrinsic cost.

Brotli quality/window defaults differ: Ferroscript uses 5/20 and Node 11/22.
The matrix reports output sizes so speed is not mistaken for equal-quality
encoder performance. The 64-MiB text Brotli decode peaks at 117.8 / 82.6 MiB
process RSS. One tiny compressed input expands to a whole 64-MiB batch;
validation before enqueue and guest GC/allocator capacity remain costs even
though native codec buffering is bounded. No allocation-traffic result is
presented as proof of lower resident memory.

For broader follow-up, profile a shared Streams bulk-byte path against the
measured 1-KiB dispatch/copy costs before changing its representation. The
measurements combine producer, promise, codec and host work, so they do not
yet establish which part deserves that architectural change. Large-expansion
batching must preserve validation and observable enqueue ordering; reducing
temporary allocation alone would not eliminate the live output payload.

Full-byte checks outside timed runs pass **16/16** 64-MiB cases: every format,
text/random, both piping directions. [Records](web-compress/large-validation.json).
The measured executable is preserved under target/; [artifact hashes and
source identity](web-compress/artifacts.json) identify the final measurement image.
The complete matrix uses the saved `ba92c049` image. The final Console merge
does not change the compression sources or algorithms. A fresh three-pair
64-MiB incompressible gzip comparison on the merged CLI measures 52.5 / 57.9
MiB/s and 288.0 / 156.9 instructions/input byte for compression, and
4,048.1 / 481.2 MiB/s and 2.0 / 9.5 instructions/compressed byte for
decompression. [Post-merge samples](web-compress/performance-integrated.json).

### Checks

Before the final origin/main update: full js_regressions default + unoptimized
passed 1,592 cases; library tests passed 547 with 28 ignored; CLI passed 23.
The strengthened first-call poisoning test also passed both compiler
configurations and native / threshold-2 / interpreter-only CLI modes.
Before the Console merge, code after merging Fetch main and deferring native contexts passes:
js_regressions **1,596 / 0** (default + unoptimized), library **548 / 0**
(28 ignored measurement/child probes), and CLI **23 / 0**. Each required
suite runs in the foreground in a MemoryMax=24G, MemorySwapMax=0 systemd
scope with a timeout and a target/ log. The exact CLI heap census and the
feature-disabled build/run also pass. Test262 was not run. The expanded
lifecycle probe reports idle 1,024: 0 native contexts; written 1,024: 16
before GC and 0 after; close/error/cancel: 0 before GC.
The required `python3 scripts/agents.py check --path .` also exits 0 in its
foreground timeout scope. No protected files or new Rust test targets changed.
After the final Console merge, all required checks are repeated: JavaScript
**1,604 / 0**, library **548 / 0** (28 ignored), CLI **24 / 0**, repository
check exit 0. The compression regression again passes all three CLI modes,
WPT again reports 318/1 with the same extension failure, interoperability is
16/16, and the exact heap/type probes pass. No compression implementation
changes were needed for that merge.
[Check record](web-compress/checks.json).


Node differences observed in this version: its constructors read the new
target prototype before converting the enum and fall back to Object.prototype
for a non-object prototype; Web IDL requires conversion first and the interface
prototype fallback. Compression accepts string chunks,
concatenated gzip members are accepted, and its writable stream uses a larger
queue than the standard's default TransformStream setup. The implementation
follows the standard in each case. The original regression normalizes those
oracle differences and separately asserts the specified behavior. Modifying
Promise.prototype.then also breaks Node's compression piping; internal
Ferroscript reactions remain independent of that method. User promise
resolution still performs specified thenable lookups.

### Reproduction

From this worktree, keep one build/test/benchmark active at a time. The scripts
retain raw logs, counter controls, generated fixtures and fetched WPT only in
target/. CPU 18 was selected outside the agent build/test CPU set; page presence
uses CPU 16 and the saved a7789ecf executable. At least three samples are used;
cases exceeding 25% throughput range or 5% instruction range receive three
additional runs using measure.py --append --cases (a JSON list of
format, kind, size, operation, engine tuples). Repeats require the same CPU
and chunk size.

```sh
bounded() { systemd-run --user --scope -q -p MemoryMax=24G -p MemorySwapMax=0 -- timeout "$@"; }
bounded 900 scripts/agent-cargo.sh build --bin ferroscript
python3 benchmarks/web-compress/fetch-wpt.py --revision 22232ef534ec4ae24fd3e8697b5024e7771de7e4
bounded 1200 python3 benchmarks/web-compress/wpt.py --out target/web-compress/wpt-lazy-final
bounded 3600 python3 benchmarks/web-compress/measure.py --cpu 18 --out target/web-compress/perf-final-code
bounded 1800 python3 benchmarks/web-compress/measure.py --cpu 18 --out target/web-compress/perf-1k-final-code --chunk 1024 --sizes 1048576 --operations compress,decompress
bounded 2400 python3 benchmarks/web-compress/memory.py --cpu 18 --out target/web-compress/memory-final-code
python3 benchmarks/web-compress/report.py
```


---

Raw evidence files over 30 KiB that this note links to are not on `main`. They are on branch `agent/web-compress` at commit `70feb548`.
