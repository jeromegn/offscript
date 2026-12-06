# Streams

Standalone branch measurements below are historical. In the combined tree, both MessageChannel-dependent Encoding cases pass (98 passes, 16 codec limitations). Combined type counts, option identities and costs are in [web-platform.md](web-platform.md).

The thirteen WHATWG Streams classes are compiled into the shared runtime from
original specification-based code in `src/web_streams.js`. They require no
embedder JavaScript, runtime evaluation, or I/O host import. The state machines
are a JavaScript prelude compiled ahead of time; buffer transfer, byte copies,
typed views, promises, hidden object state, and AbortSignal algorithms execute
in Wasm. This avoids introducing any canonical Wasm types: enabled and disabled
runtimes both have 1,014 types.

`JavascriptOptions.web_streams` defaults to true. Script and Browser runtimes
include it; Test262 forces it off. The option is included in the shared option
bitset used by runtime, unit, lazy, tier-up, and precompiled runtime identities.
Rebuild precompiled runtimes after updating. `web_streams: false` removes the
prelude, its globals, and private native helpers. Streams privately includes
AbortSignal support even if the public abort/event groups are disabled.

All constructor globals begin as configurable lazy accessors. Reading one creates only its native constructor/prototype and replaces that
global with a writable, configurable data property. The compiled state machines
initialize on the first constructor or method call; forwarding functions retain
their identity throughout. Assigning/defining an embedder replacement does not
initialize the group. Deleting/replacing a global does not replace the intrinsic
used by other stream algorithms. Constructors, methods, getters, setters and
lazy accessors use the engine's native-function stringification path.

ReadableStream implements default and byte sources, default and BYOB readers,
`read(view, {min})`, auto-allocation, cancellation, default and byte tee,
`pipeTo`, `pipeThrough`, signal/options propagation, async iteration and `from`.
The reader, controller and BYOB-request classes implement brand checks, locking,
release, desired sizes, response validation and buffer detachment. WritableStream,
its writer and controller implement queue sizing/backpressure, serialized sink
work, closing, erroring/error states, abort and the controller's intrinsic
AbortSignal. TransformStream and its controller implement transform/flush/cancel,
backpressure, errors and termination. The two queuing strategies share one size
function per realm. Stream structured-clone transfer is excluded. Experimental
owning streams, MessagePorts, browser navigation and WebAssembly.Memory are
outside this group.

The authoritative algorithms are the [Streams Standard](https://streams.spec.whatwg.org/).
Private state lives in the existing hidden Object.value slot, so receivers work
across realms without per-instance maps or global registries. Primordials are
captured before user code. Internal descriptors and source/sink dictionaries
have null prototypes; internal reactions bypass mutable Promise methods and
species. Public read promises still resolve their result objects normally,
including the observable thenable lookup. Tee uses direct read-request steps,
with the specified separate microtask for chunk forwarding. Byte queues finish
processing all fillable descriptors before resolving public BYOB reads.

## Memory and cost model

A default chunk is an object reference, with no payload copy. A pending read is
fulfilled directly without creating a chunk queue node. Queued chunks have one
linked queue entry with a reference and a numeric size. Consuming an entry drops
it immediately. Requests and their promises leave their queues when settled.
Closing/erroring clears source/sink algorithms; completing a pipe removes its
abort subscription and releases both locks. There is no stream registry.
A forced-GC churn test drops 0/100/1,000 unfinished pipes: live heap is
376,392/445,136/445,136 bytes, demonstrating bounded bookkeeping after warm-up.

High water marks provide backpressure, not a hard allocation limit. Cooperative
pull sources and pipe chains stop at the selected strategy's pressure. A push
source can ignore desiredSize and grow its queue. Tee follows the standard:
a fast branch can cause unbounded retention on an unconsumed slow branch until
that branch is cancelled. A small byte view can retain its entire transferred
backing allocation; tee's second byte branch gets an independent exact-size copy.
BYOB fills copy only the required byte ranges using native typed-array bulk
operations. Transfers reuse storage when the existing ArrayBuffer operation can
transfer ownership, and detach every previous alias. No JS per-byte copy loop
or per-byte host crossing is introduced.

## Validation and measurements

Tests are original `tests/js/web-streams-*.js` programs with output produced by
Node 24.16.0. Core regressions pass in native, threshold-2 tiered and interpreter
modes. The small original `benchmarks/web-streams/wpt-shim.js` adapter runs public
WPT files downloaded only under `target/`; the tests are never committed.
WPT revision: `33926aca0f4313541f0ac5d67d4a4ab949d50b16` (110 files fetched).
Browser GC, windows/workers, owning streams, transferable streams and
WebAssembly.Memory tests cannot be exercised by this harness.

The current core selection has 1,153 passes and four failures across 62
non-browser files. One BYOB template expects undefined from a new read after
cancellation; both Node and this implementation return the specified empty
view. Three older transform tests expect cancellation to succeed when a
synchronously following error/termination has already errored the writable
before the cancellation reaction runs. Current TransformStreamDefaultSourceCancelAlgorithm
rejects its finish promise with that stored error; this implementation follows
that current algorithm. Node 24.16.0 passes those older expectations. The new
transform-cancel tests pass here. These discrepancies are reported, not removed
from the external suite.

Presence is measured against a binary built from exact main `88555121`,
seven alternating warm visits, CPU 16, tiered mode/default threshold and
`/data/ferro-agents/shared-bench/page.js`. Instructions include process startup
and exit; compilation is excluded. RssAnon is sampled every 0.2 ms and is a
lower bound on the peak. Empty-script live bytes follow forced guest GC.

| Group | Runtime Wasm bytes | Native text bytes | Page instructions | Page faults | Peak RssAnon KiB | Empty live heap bytes |
|---|---:|---:|---:|---:|---:|---:|
| Main 88555121 | 1,760,297 | 8,507,392 | 153,959,150 | 5,174 | 18,348 | 368,600 |
| Core Streams | 1,919,366 | 9,289,728 | 154,151,682 (+0.125%) | 5,157 | 18,344 | 372,464 |
| + Encoding streams | 1,930,703 | 9,359,360 | 154,193,348 (+0.153%) | 5,062 | 18,336 | 374,080 |
| + Internal byte bridge / final cleanup | 1,928,615 | 9,424,896 | 154,108,506 (+0.096%) | 5,066 | 18,400 | 374,280 |

Raw visits: [core-presence.json](web-streams/core-presence.json).
The first implementation measured +1.76% instructions. Phase counters found
loading/instantiation metadata and feature detection: this page reads
ReadableStream without constructing one. Native per-class constructor shells
defer algorithm closure/class creation until a method or constructor call,
while preserving every public function/prototype identity. Generated prelude
bodies and private __es facades no longer receive unused host exports; they
remain reachable through the existing exported code tables. The unit compiler
now distinguishes function references from same-spelled local variables when
selecting imports/declarations. No diagnostic counters or option overrides
remain in the implementation. Runtime code size remains a real cost: core
Streams adds 159,069 Wasm bytes and 782,336 native text bytes versus main.

Throughput and allocation measurements are recorded below.


## Encoding streams

TextEncoderStream and TextDecoderStream use compiled JavaScript TransformStream
algorithms and the existing native codec kernels. They are included only when
both web_streams and text_codecs are true, and share the core group's lazy native
constructors/prototypes. The two classes add zero canonical Wasm types.
TextEncoderStream preserves a split surrogate pair and flushes a pending lone
high surrogate as U+FFFD. Its pending state is one numeric UTF-16 unit, so a
one-character substring cannot retain a large previous chunk. TextDecoderStream
preserves decoder state across chunks, supports fatal/ignoreBOM, validates
BufferSource chunks, accepts shared input via the native snapshot path and
flushes the decoder at close. Native kernels handle bytes and encoding; there
are no JavaScript byte loops. One immutable private stream-options object is
created on first decode and shared within the realm.

The native codecs currently support UTF-8 and UTF-16LE. Other encodings use the
existing optional JAWSM.textDecoderFallback factory or throw RangeError. This
group does not add the missing legacy codec implementations. The stream passes
converted fatal/ignoreBOM booleans to that factory. Decoder option members are
read once, in Web IDL order; Node 24.16.0 reads them again in reverse order.

The text regression passes in all three execution modes, including detached
inputs and fatal errors. The 11 Encoding WPT files report 96 passes and 18
failures: 16 require codecs absent from the existing native codec group, and
two require MessageChannel. Original regression cases separately verify those
detached-buffer semantics using ArrayBuffer.transfer. The SAB test helper is
adapted to use the engine's SharedArrayBuffer constructor directly, without
claiming WebAssembly.Memory support. No external test source is committed.

The Encoding row uses seven alternating visits with a matched baseline of
153,957,062 instructions, 5,060 faults and 18,352 KiB sampled RssAnon. Raw visits:
[text-presence.json](web-streams/text-presence.json). Versus the completed core
row, runtime code grows by 11,337 Wasm bytes / 69,632 native text bytes; live
empty heap grows by 1,616 bytes. Both completed groups remain under the task's
+0.2% page-instruction budget against main.

## Internal byte-body bridge

`JAWSM.streams(operation, input, action)` is one engine/embedding integration
entry, with a native lazy accessor. No host import is required. It is absent
when web_streams is false, and its property is writable/configurable so the
embedder can replace it. It uses captured intrinsic algorithms even if public
stream methods or globals have been replaced.

* `JAWSM.streams('create', pull, cancel?)` returns a byte ReadableStream with
  highWaterMark zero and a 64 KiB auto-allocation size. `pull(view)` fills the
  provided Uint8Array and returns a count, or a promise for a count. The count
  must be an integer from zero through view.byteLength; zero ends the stream.
  Cancellation calls the optional `cancel(reason)` and awaits its result.
  No pull occurs until there is demand. A pull result arriving after
  cancellation is ignored. Pull failures error the stream.
* `JAWSM.streams('consume', stream, consume?)` locks the stream, serially awaits
  `consume(view)` for each nonempty chunk, and returns a promise for the total
  byte count. Byte streams use a recycled 64 KiB BYOB allocation; default
  streams must supply ordinary ArrayBuffer-backed Uint8Array chunks and retain
  their buffer ownership. Omitting consume drains the stream. Failure cancels
  the source and releases the lock; the original error wins over cancellation
  failure. Successful completion also releases the lock.

A callback may use its view until its returned promise settles. To retain
bytes beyond that point, copy them: BYOB storage is transferred/detached and
reused on the next read. Do not transfer/detach a callback's active view.
A slow consumer retains its current chunk/backing allocation, one read's
bookkeeping, and the source's ordinary queue. The bridge adds no backlog or
host registry. Future Request/Response bodies and native compression adapters
can supply these callbacks without installing another public stream API.
CompressionStream and DecompressionStream are not implemented here.

The final byte bridge exposed another recurring cold cost: unavailable private
function imports were still serialized in the shared-runtime manifest after
those functions lost their host exports. The manifest now contains only
exported function imports. Code-table entries remain intact. This removes
unusable metadata rather than changing the runtime's callable surface.

Private codec/web state globals also no longer receive unused host exports;
compiled kernels and per-realm save/restore continue to access them directly.
The existing collection/laziness diagnostics remain exported in library-test builds. Constructor
shells already supply native names/tags/descriptors, so initialization no longer
walks the private class prototypes to duplicate that metadata.

Runtime-prelude constructor-site caches are private as well. Units start their
site numbering at manifest.new_sites and allocate separate globals, so exporting
the prelude's cache globals supplied no usable imports. Removing those exports
also avoids repeating their host export registration on every process start;
the cache state and generated fast paths are unchanged.

Streams TransferArrayBuffer creates a new buffer with the original data and
byte length, without a resize capability. Node 24.16.0 preserves resizability.
The engine follows the [current algorithm](https://streams.spec.whatwg.org/#transfer-array-buffer):
BYOB input and enqueue/response transfers yield fixed-length buffers. The byte
regression compares data/detachment output with Node and separately asserts the
specified resize behavior in the engine.

The final row uses a matched baseline of 153,960,742 instructions, 5,055
faults and the exact same main binary. Raw visits: [body-presence.json](web-streams/body-presence.json).
Final runtime code is 168,318 Wasm bytes / 917,504 native text bytes larger
than main. Export cleanup reduces metadata while the bridge adds executable
code. All three groups add zero types. The final empty live heap is 5,680
bytes above main. Sampling and seven alternating visits are unchanged.

## Chunk throughput and allocation traffic

`benchmarks/web-streams/throughput.py --chunks 100000` pins CPU 16, warms
compilation caches and then warms each process with 10,000 chunks. A 50 ms
timer yield lets background Node JIT work settle before the measured workload;
that yield is outside the reported workload time and is present in both the
N and zero processes. The driver alternates Offscript and Node 24.16.0, three
repetitions, and subtracts a zero-chunk process with the same warm-up. Reader
and identity cases use 100,000 chunks; pipeTo transfers 100 MiB as 1,600 chunks.
Default streams reuse one immutable Uint8Array: these measure stream machinery,
not payload generation or copying. Offscript uses native execution.

The final quiet run's one-minute load average was 0.44–1.03. Instructions
count all process threads, including incremental GC/JIT work triggered by the
additional workload; they are the primary metric. Table entries are medians.
Raw samples include elapsed time and load at every visit:
[throughput.json](web-streams/throughput.json).

| Workload | Chunk bytes | Offscript instructions/chunk | Node instructions/chunk | Offscript chunks/s | Node chunks/s |
|---|---:|---:|---:|---:|---:|
| reader | 1 | 19,922 | 8,013 | 877,193 | 2,439,024 |
| reader | 1,024 | 19,921 | 7,914 | 892,857 | 2,500,000 |
| reader | 65,536 | 19,980 | 8,806 | 884,956 | 2,083,333 |
| identity | 1 | 58,807 | 32,252 | 292,398 | 549,451 |
| identity | 1,024 | 58,810 | 31,934 | 294,118 | 549,451 |
| identity | 65,536 | 58,861 | 32,302 | 295,858 | 540,541 |
| pipeTo | 65,536 | 35,521 | 79,643 | 400,000 | 200,000 |

PipeTo medians correspond to roughly 4 ms / 8 ms for 100 MiB. The measured
Offscript instruction range is 35,519–35,525/chunk; Node's is 78,792–87,547/chunk.
An earlier quiet run without the timer yield varied much more for Node
(24,237–115,687/chunk; [raw visits](web-streams/pipeTo-no-idle.json)). The
quieter repeated/yielded results support a coarse comparison, not a precise
speedup claim. These are in-memory references to reused storage, not I/O
bandwidth measurements. Preliminary loaded runs (load 35–45) had much noisier
wall times; the final table replaces those with the quiet measurements.

Reader and identity cases use more instructions than Node after warm-up.
The weak dependence on chunk size points at request/reaction bookkeeping,
not byte copies, as the next profiling target. An indexed private-state or
more compact reaction representation using existing GC types merits profiling;
the measurements do not yet attribute costs to individual helper functions.

A separate managed-heap census measures the slope between 32 and 64 chunks
with no intervening full or minor collection. It counts every guest GC
object and its aligned bytes, including caller async machinery, environments,
boxed values, promises and reactions; it is not retained live heap or an
allocator/RSS estimate. [allocations.json](web-streams/allocations.json).

| Path | Guest objects/chunk | Allocated bytes/chunk |
|---|---:|---:|
| pending | 29 | 1,048 |
| queued | 17 | 600 |
| identity | 90 | 3,320 |
| pipeTo | 58 | 2,152 |

Pending-read enqueue skips the payload queue entry and resolves the waiting
read directly; this pull-driven workload still allocates a public read promise
and the normalized source-pull promise per chunk. The queued case pushes all
chunks in start, so it pays no per-chunk pull callback/promise cost and is not
a same-work comparison with pending. Private reactions allocate no unused
result capability and do not call mutable then/species hooks. Tee's internal
read steps can avoid a public read promise entirely. Identity and pipeTo still
allocate standard write/backpressure/reaction bookkeeping; no promise pool or
global request registry retains completed operations. Node allocation traffic
was not instrumented; its performance samples run without diagnostic hooks.

## Final checks

The original class-group regressions pass 21/21 native, threshold-2 tiered and
interpreter executions. External WPT results above were rerun after the byte
bridge and final runtime changes: 62 core files / 1,153 passes / 4 documented
expectation discrepancies, and 11 Encoding files / 96 passes / 18 limitations.
Network access was available; external sources remain under target only.
No Test262 tests were run, and no runner, adapter or ledger was changed.

The required foreground, time-limited, 24 GiB/no-swap checks report:

* js_regressions: 1,560 passed, zero failed, default and unoptimized compilers.
* Library: 521 passed, zero failed, 25 ignored. The explicit allocation census
  was run separately and passed with no collections during its samples.
* CLI: 21 passed, zero failed.
* `python3 scripts/agents.py check --path .`: passed (exit zero).

The first library run exposed stale diagnostics that expected private kernels
in the host import manifest. Inclusion checks now inspect actual callable-table
entries; diagnostic globals are retained only in library-test builds. These
changes do not alter production behavior. Logs are in
`target/web-streams/check-{js-regressions,lib-final,cli}.log`.

`git fetch origin && git merge origin/main` reported already up to date.
Runtime code growth is reported explicitly in the presence table; the ordinary
standalone-output/performance gate was not run. This task's +0.2% page-instruction
budget passes; fixed runtime Wasm/native code grows by 9.56%/10.78% versus main.
