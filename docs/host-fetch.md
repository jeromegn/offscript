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
integration decision. The browser still supplies its own XHR, base-URL
resolution and document networking policy. Request currently accepts absolute
URLs, including when the host transport is selected.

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
The default answer is true. A blob URL has the form `blob:null/<uuid>`;
its registry `$fs_web_blob_store` is per realm. Lookup uses the fetching
realm's registry, so a resolvable entry belongs to that registry even when
two documents have the same origin. Use the realm key to identify the
document and origin. Cross-document blob URL sharing would require a
different registry policy. Revocation and local integrity handling retain
their existing behavior.

## 6. Body transport and budget

The new public types and entry points are in `ferroscript::embedding`.

```rust
// Host trait methods
fn start_fetch(&mut self, realm: RealmId, id: FetchId, request: FetchRequest) -> bool;
fn fetch_event(&mut self, realm: RealmId, id: FetchId, event: FetchEvent);
fn fetch_upload_limit(&self, realm: RealmId) -> usize;
fn allow_local_fetch(&self, realm: RealmId, url: &str) -> bool;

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

The upload limit is per realm and defaults to zero. For bodies with a known
source, the engine checks encoded byte length before preparing a host buffer.
This includes strings, buffer sources, Blobs and encoded FormData. Building a
JavaScript Request still performs its normal body snapshot/encoding before
the transport sees it. A body supplied as a ReadableStream, or already
materialized as a stream, currently rejects with TypeError. Buffering arbitrary
upload streams under a limit and exposing a streaming upload producer are
remaining work.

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
sends `Retired` to the host for each accepted task. It does not invoke the
page's promise handlers, resolve pending reads or run the job queue. Jobs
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
ticket. After collection and checkpoint draining, both Stores had **458,528
live guest bytes**. The retirement test separately checks the Realm type
census after dropping a child with both a pending fetch and an unread head.
Only the parent Realm survived.

The warm transfer diagnostic ran against the same Script consumer in each
mode, with a 128 MiB heap growth before the sample and the mark-compact
collector. It checks the output length and that the measurement interval had
zero collections. The object count therefore includes temporary guest
allocations. The 1 KiB consumer called `bytes()`. The 16 MiB consumer used
a default reader with 256 chunks of 64 KiB.

| Body | Transport | Fetch transport crossings | Guest allocations | Guest bytes allocated | Payload bytes copied at ingress |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 KiB | JS hook, guest Uint8Array | 0 | 125 | 7,856 | 1,024 snapshot |
| 1 KiB | Rust Complete | 2 | 166 | 9,496 | 1,024 Rust to GC |
| 16 MiB | JS hook, guest byte stream | 0 | 25,608 | 17,686,320 | 0 on transfer of guest-generated chunks |
| 16 MiB | Rust Head, chunks, End | 515 | 14,556 | 17,284,392 | 16,777,216 Rust to GC |

The transport crossing count follows the exercised protocol. The large Rust
run made one start, one head delivery, 256 pull notifications, 256 chunk
deliveries and one end delivery. The JS source produced bytes in Wasm. A
Rust embedder implementing the JS hook through its own shim would also pay
its shim's transfer costs. Both small consumers copied another 1,024 bytes
to return an independently owned `bytes()` result. The default-reader
stream transfers exact-size backing stores. Header encoding, job checkpoints,
weak-sentinel imports and author callbacks are outside the transport count.

A second isolated run of the same warm consumer used the repository's Rust
global allocator counter (`examples/tier0/allocation_accounting.rs`). The
small JS and Rust paths made 4 and 23 allocator calls, requesting 392 and
1,103 bytes. The large paths made 6 and 25 calls, requesting 440 and 1,151
bytes. The harness reused its producer slice and notification Vec capacity.
These counts include Wasmtime's Rust bookkeeping during the measured calls
and exclude reserved mappings and the Wasm GC objects counted above.

A Rust request also owns its strings, header Vec and optional upload Vec.
The bridge temporarily serializes head metadata in a host Vec. Wasmtime
allocates a host-owned GC root for each live packet. These host allocations,
heap capacity, compiler memory and executable code are outside the guest
census. The first use builds the per-Store ABI cache. Per-head JSON
serialization/parsing is a remaining cost, visible in the small-response
comparison. No socket, TLS or scheduler time was simulated.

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
| Script, 894d700f JS | 7,461,917 | 588 KiB | 469,992 B |
| Script, branch JS | 7,429,013 | 588 KiB | 466,216 B |
| Script, branch Rust | 7,449,384 | 596 KiB | 467,528 B |
| Browser, 894d700f JS | 7,400,598 | 604 KiB | 454,520 B |
| Browser, branch JS | 7,389,247 | 600 KiB | 451,560 B |
| Browser, branch Rust | 7,405,592 | 596 KiB | 455,616 B |

Relative to the reference, Rust-mode Script used 0.17% fewer instructions
and 8 KiB more anonymous memory. Browser used 0.07% more instructions and
8 KiB less anonymous memory. The classes, per-request state, keepalive
counter and host ABI cache materialize on demand. The selected runtime has
extra fixed guest code and imports. The shared Rust linker registers four
functions once at linker construction. Wasmtime's compiled runtime text
on this branch grew from 7,876,608 to 7,921,664 bytes (+44 KiB) when
selecting Rust in Script, and from 7,802,880 to 7,843,840 bytes (+40 KiB)
in Browser. The measurements do not establish
zero total startup overhead. Reproduce the diagnostic with
[host_fetch_startup_probe.rs](../examples/host_fetch_startup_probe.rs) and
the repository's perf counter FIFO protocol.

## Verification

The JavaScript regression harness passed all 901 cases. The full library
suite passed 684 tests and ignored 33. The CLI suite passed all 28 tests.
The branch passed `scripts/agents.py check --path .`. The warm transfer
diagnostic also passed when run explicitly with the mark-compact collector.
Test262 was excluded as requested.

The performance gate passed against the supplied 894d700f binary with a
5% Zoo score budget, a 15% compile-time budget and a 2% output-size budget.
The largest score decrease was 2.3% (crypto), the largest compile-time
increase was 1.2%, and output size was identical for every workload.
