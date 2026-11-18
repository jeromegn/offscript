# Embedding native Fetch

A document calls the built-in `fetch`. Rust receives its normalized request
and the policy key of the function's realm. The embedder performs the network
operation outside the Store and delivers results between guest turns. The
Store owns the JavaScript promises, Responses, streams and cancellation state.

## 1. Browser configuration

Use these options when preparing the runtime and compiling its units.

```rust
JavascriptOptions {
    host_fetch: true,
    web_fetch: Some(true),
    web_fetch_browser_rules: true,
    web_headers: Some(true),
    web_blob: Some(true),
    web_form_data: Some(true),
    web_abort: Some(true),
    web_streams: true,
    web_url: true,
    text_codecs: true,
    web_clone: true,
    ..Default::default()
}
```

Remove the page shim for fetch, Request, Response and Headers. Use the native
FormData, Blob, File, URL (including createObjectURL and revokeObjectURL),
URLSearchParams, stream constructors/readers/controllers, text codecs,
structuredClone, AbortController and AbortSignal. In particular, a shim signal
lacks the native brand checked by Request. The feature predicates for Fetch
require Headers, FormData and clone. FormData requires Blob, which in turn
requires Streams, codecs and URL. Streams includes private abort support.
Opting into public AbortController/AbortSignal gives scripts compatible
signals. Public Event/EventTarget interoperability is a separate browser
integration decision. The browser still supplies XHR and document networking
policy. Implement `fetch_base_url` to supply each document's current API base
after history navigation or a change to its base element.

Link the Browser runtime with `embedding::link_page`. Assign the first
document's key with `embedding::set_realm_id` before running page code and
pass each child document's key to `embedding::create_realm`. The Browser
realm fixture follows this sequence and materializes fetch in the child
before the parent.
The worker test instantiates a separate linked Script runtime.

## 2. Fetching document

At 894d700f, `$fs_web_fetch_handler` appears in `realms::AGENT_GLOBALS`.
The existing `realm_policy_browser_jawsm_services_are_agent_wide` regression
installs a handler in the parent and replaces it in the child. That contract
continues to apply to the default JavaScript transport.

Rust transport selection applies to the compiled runtime. Each Store has its
own Host. The private import receives `fs_realm_host_id()` at dispatch. It
reads the same private Realm record or first-realm scalar as `allow_dynamic`.
The realm-dispatch test checks the recorded IDs on a borrowed child fetch, a
child function invoked by the parent, and a parent callback invoked from that
child. Later events carry the original key even if the host completes from
another realm. WebAssembly streaming APIs consume the already started Fetch
Response. The module loader's independent `Host::load_module` contract is
unchanged.

Request string inputs, including the input to `fetch`, `RequestInit.referrer`
and `Response.redirect` use the existing URL parser. When that parser reaches
a relative input without a base, the private transport asks the Host for the
called function's realm's API base URL and resolves against it. There is no
base cache. Absolute inputs, including malformed absolute URLs, make zero
base calls. An absent or invalid base produces TypeError. An existing Request
already carries a parsed URL. Empty referrer and `about:client` retain their
Fetch meaning. The final URL supplied by either transport is absolute.
The default JavaScript transport keeps its absolute-only parsing. The
two-document regression also changes a base between calls and counts hooks.

## 3. Privacy

Selecting `host_fetch` removes installation of the setter. Preludes in every
new realm capture a one-time private operation and delete the bootstrap
binding. The host import and completion export live on the engine's Wasm
instance. Neither is a page global. Assigning an ordinary property named
`JAWSM.setFetchHandler` has no effect on dispatch. The page may still wrap
its own global fetch as with any writable built-in. The transport remains on
the Rust Host. The browser no longer needs a JavaScript handler installation
or a setter lockdown for this service.

## 4. Visible responses

Rust selects a `FetchKind` after applying origin/CORS checks, preflight,
redirects, cache, credentials, cookies, referrer and integrity policy. For
`Cors`, supply only CORS-safelisted response headers and headers exposed by
the response, handling wildcard exposure according to the credentials mode.
The safelist is Cache-Control, Content-Language, Content-Length, Content-Type,
Expires, Last-Modified and Pragma.
Rust owns this selection. The engine removes Set-Cookie and Set-Cookie2 for
both Basic and Cors and creates an immutable Headers object.

| Kind | Status and text | URL and redirected | Headers and body |
| --- | --- | --- | --- |
| Basic | Supplied status (200–999) and text | Final URL stripped of fragment, or request URL, plus supplied redirected flag | Filtered headers and supplied body |
| Cors | Same | Same | Host-filtered CORS header view and supplied body |
| Opaque | 0 and empty | Empty and false | Empty and null |
| OpaqueRedirect | 0 and empty | Underlying URL list remains visible through URL and redirected | Empty and null |
| NetworkError | Fetch rejects with TypeError | No Response | No body |

HEAD and null-body statuses discard the supplied body before copying bytes.
A visible status outside 200–299 yields `ok === false`, including status 0.
The Rust tests check clones, response metadata, bodies and network failure.
The browser-only expectations follow the [Fetch Standard, filtered responses](https://fetch.spec.whatwg.org/#concept-filtered-response).
A loopback Node 24.16.0 fetch returned basic/201/true and basic/699/false,
with a fragment-free URL and readable header and body in both cases.

## 5. Local URLs

Before serving data or looking up a blob, the selected runtime calls
`allow_local_fetch(realm, url)`. False rejects the promise with TypeError.
The default answer is true. A blob URL has the form `blob:null/<uuid>`.
The owning document's `$fs_web_blob_store` holds its URL entries and Blobs.
A local hit uses this table directly. On a miss, a Rust-transport runtime
looks in other nonempty registries of the shared runtime in that Store.
Before exposing a matching Blob, it calls
`allow_cross_realm_blob_fetch(fetching_realm, url, owning_realm)`.
Its default is false. The embedder applies its origin or storage-partition
rule there. The permission receives the original URL including its fragment.
Lookup strips the fragment, supports byte ranges, and leaves revocation with
the owner. A response already accepted retains its immutable Blob parts.
The JavaScript transport continues to search only its own registry.

The Store directory holds one weak guard per nonempty registry and zero URL
strings or Blob references. Assign the owner ID before author code registers
URLs and keep it stable for the document's lifetime. A foreign lookup takes at most one hash-table
probe per registered document. There are at most 1,024 directory entries.
On the measured 64-bit build each entry occupies 48 bytes, for at most
48 KiB of Vec storage plus weak guards. One typed lookup export is cached
on first foreign access. The cache follows the last runtime used by the
Store and contains no guest roots.
At capacity the runtime reclaims dead guards before rejecting creation of
a new registry with TypeError. A document with an existing registry can
continue creating URLs subject to its Store memory budget. Revocation removes
the URL immediately and unregisters an empty table. `retire_fetches` removes
all directory entries for the retiring ID, even if there are no HTTP fetches.
Its return count includes pending uploads and accepted network requests.
GC can reclaim an unretired unreachable registry and its realm. A later
lookup or capacity sweep removes its dead guard. Creating or inspecting
a directory guard adds no JavaScript kept-object root. The tests exercise
approval and refusal in both documents, revocation while a second URL is
live, and collection of a child that registered a URL. Local integrity
verification retains its existing restrictions.

## 6. Body transport and budget

The new public types and entry points are in `ferroscript::embedding`.

```rust
// Host trait methods
fn start_fetch(&mut self, realm: RealmId, id: FetchId, request: FetchRequest) -> bool;
fn fetch_event(&mut self, realm: RealmId, id: FetchId, event: FetchEvent);
fn fetch_upload_limit(&self, realm: RealmId) -> usize;
fn allow_local_fetch(&self, realm: RealmId, url: &str) -> bool;
fn fetch_base_url(&self, realm: RealmId) -> Option<String>;
fn allow_cross_realm_blob_fetch(&self, realm: RealmId, url: &str, owner: RealmId) -> bool;

pub fn deliver_fetch<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    id: FetchId,
    reply: FetchReply<'_>,
) -> wasmtime::Result<bool>;

pub fn retire_fetches<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    realm: RealmId,
) -> wasmtime::Result<usize>;
```

`start_fetch` transfers an owned FetchRequest to the embedder. Its fields
are url, method, headers (alternating normalized name/value strings), mode,
credentials, cache, redirect, referrer, referrer_policy, integrity, keepalive,
duplex and body (`Option<Vec<u8>>`). Return true to accept a ticket or false
to reject. Enforce network quotas before accepting. The default refuses. Keep the ticket in the network task and
post replies to the Store's owner. `FetchHead` carries kind, status,
status_text, url, redirected and name/value header pairs.

| Delivery | When to use it |
| --- | --- |
| `Complete(head, Option<&[u8]>)` | A complete response in one call. None gives a null body. An empty slice gives a readable zero-length body. |
| `Head(head)` | Resolve fetch and expose a streaming body. For a hidden response, HEAD request or null-body status this delivery finishes the ticket immediately. |
| `Chunk(&[u8])` | After `FetchEvent::Pull(n)`, send one nonempty slice of at most n bytes. Each new pull grants a new credit. |
| `End` | Finish a streamed body, including an empty stream. EOF and failure can arrive without pull credit. |
| `NetworkError` | Reject a pending fetch or error its exposed body with TypeError. |

Drive the normal job checkpoint after delivery. A slow consumer has at most
one outstanding chunk credit (at most 64 KiB, reduced for a pending BYOB
view). Bound the embedder's own network queues accordingly. Supplied bytes
are borrowed only during delivery and copied directly into one packed Wasm
GC array per accepted payload. A buffered Response shares that immutable
array as a Blob part. A stream chunk transfers the array's backing storage
through the byte controller. Later Body reads can allocate a consumer's
ArrayBuffer, decode text or copy into a BYOB view. These consumer operations
have separate costs.

Ingress bytes count against the configured Store GC heap. The bridge calls
`runtime_charge` for transferred byte counts. The embedder owns its network
buffers and the returned request Vec outside that heap and must budget them
separately. Runtime packet roots scale with accepted requests, and each Store
caches one completion ABI. Out-of-order and oversized chunks return an error
while preserving credit. Unknown or terminal tickets return Ok(false). Guest
allocation or embedder budget failure is an embedding error; the host can
deliver NetworkError when a byte allocation fails before dispatch.

The upload limit is per realm and defaults to zero. Known body sources are
checked against their encoded byte length before Rust receives a buffer.
For a ReadableStream or a Request whose stream has already materialized,
Fetch takes a native default reader. It checks each Uint8Array's live length
against the remaining limit before copying it. Bytes occupy packed arrays
in the bounded Store GC heap. The first page is sized for the incoming chunk
with a 1 KiB minimum. Later pages grow up to 64 KiB. All capacities are
clamped to the remaining quota. Fetch therefore owns at most the limit in
page capacity plus the current source chunk, including when that chunk
alone exceeds the limit. A producer's own queues and backing allocations
are outside this consumer budget.

At EOF Rust reserves exactly the initialized byte count and copies each page
range directly into the request Vec. There is no second contiguous guest
body. A provisional ticket makes the read visible to realm retirement.
Exceeding the quota rejects fetch with TypeError and cancels the stream.
Aborting before dispatch rejects and cancels with the signal's exact reason.
The network Host gets a start only after a successful read. Abort, rejection,
retirement and dispatch detach the page list so the guest collector can
reclaim it. Direct streaming from a page to a Rust network producer remains
out of scope.

### Request construction costs

A standalone `new Request` can be inspected, cloned or sent from another
realm after the quota changes. It keeps the normal body snapshot semantics.
For a buffer view of N valid bytes the constructor allocates and copies
exactly N payload bytes. If the caller retains a backing buffer of B bytes,
both B and N can be live. A 16 MiB whole-buffer input therefore leaves up
to 32 MiB of payload live before any network dispatch. Large snapshots may
use the runtime's existing linear-memory buffer allocator. If the host later
accepts this body, a linear or multipart source also needs an N-byte packed
guest array to assemble the upload, followed by the N-byte Rust Vec. A single
whole packed part can go directly to the copy-out operation. An existing Blob
shares immutable parts. A primitive string remains a string until encoded,
with a possible well-formed UTF-16 replacement of up to two bytes per input
code unit.

For URLSearchParams with C input UTF-16 code units and N serialized bytes,
the percent encoder may allocate 9C scratch bytes in total across fields.
It makes an exact-size copy for each escaped field, totaling at most N bytes.
The serializer then builds the N-byte joined ASCII string, and Fetch makes
the N-byte snapshot. These are allocation totals across stages.
FormData holds emitted UTF-8 text, multipart framing
and references to immutable file parts. If the serialized size is N and
the shared file payload is F, the multipart snapshot owns N−F payload bytes,
plus part descriptors and temporary normalized/escaped strings. These
standalone constructor costs have no transport-quota cap.

HTTP(S) `fetch` reads the realm limit once per upload. When constructing
its own Request for a live signal, it checks the limit before copying a
BufferSource. It rejects an over-limit primitive
string length before well-formed conversion. For form inputs it first sums a
lower bound from existing string lengths, separators or multipart boundaries,
filenames, MIME strings and file lengths. This bounds encoding scratch by
O(quota) even when escaping expands a field. Encoded byte length is the
final acceptance check. Author conversions/getters and queues may allocate
independently. A pre-aborted request follows ordinary Request validation and
then rejects with the abort reason.

## 7. Abort, cancellation and collection

An already aborted native signal rejects with its exact reason before work
starts. For an accepted request, `Aborted` tells the network task to stop,
before or after the head. After a buffered Complete or End the network task
has finished and its Rust ticket is gone. An unread buffered Response still
owns the guest bytes and abort subscription needed for a later body read.
A body cancellation during streaming sends `Cancelled`.
An unreachable unread streaming response sends `Collected` after GC and a
job checkpoint drain its weak notice. A live reader can continue reading
after loss of the Response wrapper. Network failure, abort and late delivery
race through the same Store-owned ticket. No cross-thread Wasm roots or
concurrent Store access are required.

## 8. Retirement and workers

Use distinct RealmIds for independently retired documents. Call
`retire_fetches` before dropping the document roots. It removes matching
tickets, refunds pending keepalive bytes, unsubscribes the private abort
algorithm and removes weak body watches using native Wasm operations. It
sends `Retired` to the host for each accepted network task. It also discards
provisional upload tickets and the retiring realm’s blob directory entries.
The page's promise handlers and pending reads stay dormant during retirement. Jobs
already queued by the application still follow the normal realm teardown
contract. The ticket IDs are process-unique, so delivery to the wrong Store
or a replaced document cannot resolve another fetch. Worker Stores use the
same Host trait and between-turn calls. See [realm retention](realm-retention.md).

## 9. Cache identity

`host_fetch` defaults to false, including when deserializing old options. Bit
47 of `units::option_bits` and the matching decoder select the implementation.
The existing presence/value bits still identify the other Fetch groups and
bit 40 selects browser rules. Pass matching options when preparing, compiling
and enabling the runtime. An embedder that keys its cache by the engine
identity needs no additional cache-key field or per-realm registration.

## Transfer measurements

`host_fetch_worker_churn` ran 1,000 and 10,000 requests in separate worker-like
Script Stores. Each run split evenly between a consumed buffered response,
network failure, abort before head and collection of an unread streaming
response. It counted exactly one abort/collection notice for each applicable
ticket. After collection and checkpoint draining, both Stores had **456,368
live guest bytes**. The retirement test separately checks the Realm type
census after dropping two children with blob URLs. One was explicitly retired
with a pending fetch and an unread head. The other simply lost its last
document root. Only the parent Realm survived.

The warm transfer diagnostic ran against the same Script consumer in each
mode, with a 128 MiB heap growth before the sample and the mark-compact
collector. It checks the output length and that the measurement interval had
zero collections. The object count therefore includes temporary guest
allocations. The 1 KiB consumer called `bytes()`. The 16 MiB consumer used
a default reader with 256 chunks of 64 KiB.

| Body | Transport | Fetch transport crossings | Guest allocations | Guest bytes allocated | Payload bytes copied at ingress |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 KiB | JS hook, guest Uint8Array | 0 | 127 | 7,936 | 1,024 snapshot |
| 1 KiB | Rust Complete | 2 | 164 | 9,472 | 1,024 Rust to GC |
| 16 MiB | JS hook, guest byte stream | 0 | 25,610 | 17,686,400 | 0 on transfer of guest-generated chunks |
| 16 MiB | Rust Head, chunks, End | 515 | 14,554 | 17,284,368 | 16,777,216 Rust to GC |

The transport crossing count follows the exercised protocol. The large Rust
run made one start, one head delivery, 256 pull notifications, 256 chunk
deliveries and one end delivery. The JS source produced bytes in Wasm. A
Rust embedder implementing the JS hook through its own shim would also pay
its shim's transfer costs. Both small consumers copied another 1,024 bytes
to return an independently owned `bytes()` result. The default-reader
stream transfers exact-size backing stores. Header encoding, job checkpoints,
weak-sentinel imports and author callbacks are outside the transport count.
These GETs used absolute URLs and had no upload. A relative URL adds one
base import per input needing a base. A streamed upload adds one quota
query and two import calls to reserve and release its provisional ticket.
Appending upload chunks uses guest bulk copies with no per-chunk transport
crossing. Foreign blob reads check local policy, enter the Store directory
and perform one guest table probe per candidate until a match.

A second isolated run of the same warm consumer used the repository's Rust
global allocator counter (`examples/tier0/allocation_accounting.rs`). The
small JS and Rust paths made 4 and 23 allocator calls, requesting 392 and
1,103 bytes. The large paths made 6 and 25 calls, requesting 440 and 1,151
bytes. The harness reused its producer slice and notification Vec capacity.
These counts include Wasmtime's Rust bookkeeping during the measured calls
and exclude reserved mappings and the Wasm GC objects counted above.

A Rust request also owns its strings, header Vec and optional upload Vec.
On the measured build the lazily allocated Store fetch state is 64 bytes
and each ticket entry is 56 bytes, excluding its tree node and GC root.
The bridge temporarily serializes head metadata in a host Vec. Wasmtime
allocates a host-owned GC root for each live packet. These host allocations,
heap capacity, compiler memory and executable code are outside the guest
census. The first use builds the per-Store ABI cache. Per-head JSON
serialization/parsing is a remaining cost, visible in the small-response
comparison. At e9de4723 the 1 KiB counts were 125 guest allocations for JS and
166 for Rust. The separate HTTP service's compact format covers different
metadata and imposes its own header limits. A direct encoding for this bridge
remains separate work. No socket, TLS or scheduler time was simulated.

## Empty-runtime startup

The startup probe prepares and instantiates the matching shared runtime before
enabling instruction counters. It measures `fs_runtime_start` and, for
Browser, `page_init`, with all the Fetch prerequisites enabled and no author
work. Both variants used the same Wasmtime Browser engine profile. RssAnon
is the change across that interval in /proc/self/status. These are medians
of three fresh processes per configuration. Compilation, native-module
mapping, linker construction and dynamic-runtime registration are outside
the interval.

| Variant and transport | Start instructions | RssAnon increase | Guest heap occupied before GC |
| --- | ---: | ---: | ---: |
| Script, 894d700f JS | 7,461,808 | 588 KiB | 469,992 B |
| Script, e9de4723 Rust | 7,448,644 | 596 KiB | 467,528 B |
| Script, current JS | 7,454,783 | 596 KiB | 469,336 B |
| Script, current Rust | 7,436,659 | 600 KiB | 465,608 B |
| Browser, 894d700f JS | 7,400,488 | 604 KiB | 454,520 B |
| Browser, e9de4723 Rust | 7,404,168 | 596 KiB | 455,616 B |
| Browser, current JS | 7,395,901 | 600 KiB | 455,848 B |
| Browser, current Rust | 7,385,993 | 600 KiB | 450,120 B |

The configurations were interleaved. Compared with e9de4723, the Rust
transport used 0.16% fewer startup instructions in Script and 0.25% fewer
in Browser. The median increase in RssAnon was 4 KiB in each runtime. Across
the three current Rust samples the RssAnon readings spanned 44 KiB in Script
and 36 KiB in Browser, so this run cannot resolve a 4 KiB difference reliably.
Fetch classes, request state, upload pages and the blob directory remain
lazy. The shared linker registers seven private Fetch imports once.
Wasmtime compiled text grew from 7,921,664 to 7,942,144 bytes (+20 KiB)
for the selected Script runtime and from 7,843,840 to 7,868,416 bytes
(+24 KiB) for Browser. Current JavaScript-hook runtime text was 7,888,896
and 7,811,072 bytes respectively. Reproduce the measured interval with the
[startup probe](../examples/host_fetch_startup_probe.rs) and the repository's
perf counter FIFO protocol.

## Verification

The JavaScript regression harness passed all 901 cases. The full library
suite passed 687 tests and ignored 33. The CLI suite passed all 28 tests.
After the full library and JavaScript runs, the quota-timing adjustment
passed all 21 active Fetch-selected library tests, and the lazy blob lookup
cache passed all nine active Host Fetch tests. The CLI suite, allocation
diagnostic and startup samples used the final implementation.
The branch passed `scripts/agents.py check --path .`. The warm transfer
diagnostic also passed when run explicitly with the mark-compact collector.
Test262 was excluded as requested.

The performance gate passed against the supplied 894d700f binary with a
5% Zoo score budget, a 15% compile-time budget and a 2% output-size budget.
The largest score decrease was 1.66% (splay), the largest compile-time
increase was 1.43% (crypto), and output size was identical for every workload.
