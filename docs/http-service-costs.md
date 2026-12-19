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

## Concurrency and host costs

A development build with the other compiler changes in this round was
measured on one pinned worker with one separate load-generator core.
Both servers received the same HTTP requests. Each entry is the median
of three warmed runs of the 12-product SSR route. Timing varied with
host load, so the values describe this investigation.

| Connections | VM requests/s | Standalone requests/s | VM CPU µs/request | VM guest µs/request | VM exits/request |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 8,695 | 7,986 | 98.79 | 71.85 | 1.000 |
| 4 | 13,430 | 12,161 | 74.43 | 59.84 | 0.483 |
| 8 | 13,946 | 12,858 | 71.55 | 60.10 | 0.222 |
| 16 | 15,952 | 13,643 | 62.61 | 53.21 | 0.104 |
| 32 | 16,122 | 14,368 | 61.99 | 53.40 | 0.050 |
| 64 | 16,064 | 13,734 | 61.82 | 53.36 | 0.033 |

At 16 connections the client used 20% of a core on SSR and 84% on
the fixed response. Short routes need more load-generator capacity
per server core. Doubling from 16 to 32 connections gained about 1%
in throughput and increased median p99 latency from 1.40 to 3.63 ms.
The standalone server and the VM use different engine configurations,
including epoch deadlines in the standalone server and fixed memory
layouts in the VM.

Separate hardware counter samples showed nearly constant VM user
instructions from one to 32 connections, around 1.02 million per
request. User cycles dropped from 403,000 to 284,000, branch misses
from 1,732 to 307 and instruction cache fills from beyond L2 from
13,336 to 1,656. The standalone server showed a similar effect.
Grouping sampled hot functions nearly halved instruction TLB misses
on the standalone server but did not improve CPU time.

A single-connection control sent requests over one keep-alive socket,
checking the status, application header and exact bytes of every
response. Keeping 32 HTTP/1.1 requests in flight on that socket reduced
user cycles from 395,000 to 328,000 and kernel cycles from 85,000 to
52,000 per request, even though each request still needed its own VM
exit. Separate connections let the VM batch guest work, saving another
44,000 user cycles and 19,000 kernel cycles in the 32-connection run.
The measurements include different client request patterns and do not
isolate the cost of a single VM exit.

At 16 connections the VM reported 54.25 µs inside guest execution out of
63.60 µs of total CPU per SSR request. A separate sample assigned 86% of
cycles to that boundary. Host HTTP parsing, headers and writing accounted
for about 1.5%, Tokio for 0.8%, VM framing for 0.6%, and memory copies
for 0.4%. The fixed response spent only 43% inside the guest and about
37% in other kernel work. Optimizing host framing alone therefore has
little room to improve the SSR route.

## Request text and short runs of ASCII

The HTTP decoder used to build an array of 32-bit values and convert it
again before wrapping a string. It now writes UTF-16 units straight into
a single packed array using the runtime's UTF-8 kernel. Invalid input
restarts the replacement decoder in that same array. A complete initial
BOM is stripped once when requested. Latin-1 output gets an exact byte
array. Wider output is trimmed when more than a quarter of its allocated
capacity would be unused. The input and output packet copies use the
existing codec kernels, preserving the diagnostic byte counter and the
portable Wasm fallback.

Both shared codec directions used to scan until a non-ASCII byte or
code unit and then discard the result if fewer than 16 ASCII units were
found. The next position repeated almost all that work. The kernels
now consume the short run as soon as it is known. The two-unit probe
and remaining-space checks still prevent speculation past a source or
destination limit. The HTTP rope writer separately skips 32 positions
after a run shorter than four units to avoid repeated bulk calls in
densely mixed text.

A warmed call to the shared TextEncoder kernel with an existing input
string and destination buffer isolated this effect. The driver checked
the byte count, code-unit count and final output bytes. These are the
medians of three 4,000-minus-1,000 call pairs, with only the minimum
accepted run changed. All inputs repeated the given pattern to about
8 KiB of UTF-8.

| Repeated pattern | Instructions before | After | User cycles before | After |
| --- | ---: | ---: | ---: | ---: |
| 2 ASCII + ☀ | 425,759 | 365,337 | 75,501 | 67,990 |
| 4 ASCII + ☀ | 612,740 | 269,641 | 105,385 | 50,879 |
| 8 ASCII + é | 783,415 | 226,542 | 121,053 | 51,383 |
| 12 ASCII + ☀ | 922,175 | 169,001 | 151,460 | 34,586 |
| 16 ASCII + ☀ | 107,469 | 107,472 | 18,290 | 18,334 |

A separate driver dispatched complete POST requests to a handler that
returns the result of `request.text()` as its response. This comparison
replaced the codec and packet copy helpers in a fixed whole-program
module, with bulk request arrays and three warmed 4,000-minus-1,000
request pairs. Re-encoding both modules the same way gave 1,569,408
bytes before and 1,569,320 after.

| Input, about 8 KiB | Instructions before | After | GC bytes before | After |
| --- | ---: | ---: | ---: | ---: |
| ASCII | 51,219 | 51,236 | 27,328 | 27,328 |
| One ☀ between ASCII halves | 812,504 | 113,578 | 68,304 | 35,520 |
| Bytes ED A0 80 between ASCII halves | 812,799 | 123,475 | 68,312 | 35,528 |
| Repeated 12 ASCII + ☀ | 785,426 | 396,396 | 66,104 | 35,512 |
| Repeated é | 934,984 | 470,048 | 56,016 | 39,632 |
| Repeated 世界 | 690,795 | 482,290 | 57,368 | 40,992 |

The measured helper bodies matched the final CLI output. A separate
one-worker socket check compared exact response bytes and a per-request
header across 936 POST inputs in each server, including all single-byte
inputs, malformed sequences, BOMs, short runs, random bytes and bodies
over 512 KiB. Both servers also passed the 168 mixed-width response
checks with concurrent readers and disconnected clients.

## Request IDs and global lookups

Standalone workers use increasing request IDs. Inserting and deleting
a numeric property converts its key to decimal on both operations.
The runtime already caches those strings for IDs below 256. The VM
reuses even IDs from 2 through 64 in a batch, so keeping the existing
dictionary for small IDs also covers its steady state.

For larger IDs the first active request uses a single reusable slot.
Concurrent requests continue to use the null-prototype dictionary.
A count of those entries prevents an ID from occupying both stores
when the first request finishes before the others. Completion, failure,
stream EOF and cancellation all release the request. A second cancellation
does nothing. Fetches and timers check the same owner registry.

In whole programs the HTTP dispatch and Web API preludes now share the
program's global binding records. Their reads still check binding epochs
and fall back on redefinition. This does not move the prelude boundary
or change function source reflection.

A paired run used one worker, a separate load-generator CPU, 16 clients
and four samples per build in ABBA order. These are median user-space
instructions per request including transport. Concurrent builds made
wall time and tail latency noisy.

| Route | Standalone before | After | Whole VM before | After |
| --- | ---: | ---: | ---: | ---: |
| Fixed | 117,072 | 110,028 | 99,719 | 97,979 |
| SSR, 3,489 bytes | 939,202 | 929,578 | 829,110 | 827,232 |
| SSR, 6,705 bytes | 1,654,334 | 1,642,616 | 1,465,967 | 1,463,051 |

The VM native artifact grew from 21,660,752 to 21,786,688 bytes.
Standalone process PSS on the larger response grew from 102.3 to
103.9 MiB. The fast slot removes temporary key allocations. It also
introduces one long-lived registry object per worker.
