# HTTP dispatch and response encoding

A warmed request constructs a request object and body, runs the application,
then turns the result into a response packet. On the standard fixed route,
the original whole-program guest spent about 94,200 instructions on this
sequence per request. Even a fetch handler returning a 13-byte constant
response took 36,300 instructions. This made repeated setup worth profiling
independently of rendering.

## Where work was removed

* The compact packet decoder already reads the five envelope words to
  locate the metadata. It now returns them alongside the six metadata
  fields. The event handler avoids five separate native reads. Legacy
  JSON events still read the envelope and convert header pairs.
* Incoming request fields are initialized in one sequence. The object
  still uses the current Request prototype, inherited setters remain
  observable, and headers and cancellation signals are created on demand.
  The compiler now prefers a run of two or more independent fields over
  a leading singleton when assigning its one store cache.
* Multiple private instance fields share their lexical environment for
  one initializer invocation. A matching first instance brand with no
  static slots permits direct access only in the expected state. A
  declaration requires an uninitialized slot, while a write requires an
  initialized field. Other cases retain the descriptor and brand checks.
* Compact property additions follow the runtime's linear probing through
  hash collisions. Instrumenting a warmed SSR request found 50 repeated
  misses that disappeared when the generated lookup followed the probe
  sequence. The table stays at most half full. No new cache is retained.
* A single wide character used to force an entire mixed response rope
  through an intermediate UTF-16 array. The encoder now sizes the output
  once and writes the original leaves directly. It reuses a 64-entry
  traversal stack, clears references on both success and fallback, and
  flattens subtrees beyond its depth bound. A leaf ending in a high
  surrogate forces a flat pass so that a pair split between leaves still
  produces one Unicode scalar. Invalid surrogates encode as U+FFFD.
  Streaming, flow control and the VM transport are unchanged.

## Isolated measurements

The baseline was `0372c55ae`. A temporary Wasm entry point dispatched
the same complete compact request packet repeatedly with bulk responses
enabled. Each call checked the status and body length. Measurements used
a warmed native cache and one pinned core. They subtract 1,000 requests
from 4,000 for SSR and 10,000 from 40,000 for smaller handlers. Values
are medians of three or five pairs. Allocated bytes are the delta of
occupied plus reclaimed WasmGC bytes. They measure allocation traffic
and do not include native code or resident page costs.

Replacing only the UTF-8 encoder in the baseline whole-program module
gave the following results per request.

| Handler | Instructions before | After | Cycles before | After | GC bytes before | After |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Standard 12-product SSR | 1,251,436 | 1,252,371 | 371,153 | 358,984 | 90,480 | 90,480 |
| Same SSR with ☀ after the doctype | 1,458,113 | 1,254,731 | 405,467 | 351,393 | 97,472 | 90,480 |
| 8,195-byte response with one ☀ | 402,074 | 39,951 | 96,506 | 11,808 | 26,984 | 10,576 |
| Flat string of 2,048 ☀ characters | 223,167 | 202,731 | 44,382 | 41,288 | 8,384 | 8,384 |

The encoded module grew by 835 bytes, about 0.02%. Timing varied with host
load. The standard SSR case showed no meaningful instruction change.
A separate isolated run of the property probe change on that same page
reduced instructions from 1,251,423 to 1,233,587 without changing GC
allocation. Changes to the application or prelude can move property
identifiers to different hash buckets, so these savings vary by build.
The request initialization and packet prototype reduced the 13-byte
handler from 36,293 to 31,435 instructions and from 2,248 to 2,144 GC
bytes. These individual comparisons overlap and should not be summed.

## Correctness checks

The private-field regression covers declaration order, accessors,
repeated branding, derived receivers and static fields. HTTP session tests
interleave compact and legacy events and compare response bytes across
surrogate boundaries. An additional one-worker stress run checked 168
responses in each of the standalone and VM servers, including mixed
widths, lone and paired surrogates, and sizes through 512 KiB. The run
also disconnected eight slow readers while serving concurrent requests.
