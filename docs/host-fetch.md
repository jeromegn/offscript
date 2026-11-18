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

### Host-served document schemes

With a Browser runtime and `host_fetch: true`, implement
`allow_fetch_scheme(realm, scheme)` to return true for schemes your transport
serves, for example `file`. The default is false. The hook gets the fetching
function's realm and the lowercase scheme without a colon. It runs once on
the initial dispatch, before ticket allocation or reading a stream upload.
A refusal rejects fetch with TypeError. An ordinary Request constructor
only parses and validates its URL, so constructing or cloning a file Request
does not consult policy. Borrowing a child realm's fetch applies the child's
policy even when another realm constructed the Request.

HTTP and HTTPS take their usual path, including the bad-port check. The
runtime handles data and blob through their local policy hooks. It rejects
about and javascript before the host hook. Script runtimes and the JavaScript
transport retain their existing scheme rules. An approved custom scheme uses
the ordinary transport for upload limits, abort, replies and realm retirement.
Its URL may include a port blocked for HTTP. The host owns port and resource
access policy for that scheme. Scope file access to the document in the host
when opening the resolved path. The hook approves a scheme, while
`start_fetch` receives the full normalized URL with its fragment removed.

The transport's internal `.document` flag is used only by `extraScheme`.
Fetch consults it when preparing a direct upload (including its size limit
and BufferSource snapshot) and again at scheme dispatch. Both uses keep file
and custom scheme access an opt-in for Browser documents.

Normal Request validation still applies. The runtime rejects URL userinfo,
forbidden methods (CONNECT, TRACE, TRACK), bodies on GET/HEAD, locked or
disturbed bodies, invalid option combinations and disallowed no-CORS methods.
Stream inputs require `duplex: "half"` and cors or same-origin mode. Browser
header guards, snapshot and upload limits and keepalive rules also apply.
Mode defaults to cors, credentials to same-origin, referrer to about:client
and referrer policy to the empty string. An explicit relative referrer uses
the document base. The host applies origin and credentials rules, computes
the outgoing referrer using the fetching document, and selects the response
kind for its resource. Fetch leaves file URL handling to the implementation.
[Fetch scheme handling](https://fetch.spec.whatwg.org/#scheme-fetch).

### Request headers on the wire

With `host_fetch` selected in any runtime, including a worker's Script Store,
`FetchRequest.headers` contains the normalized headers the script supplied.
Body extraction can also supply Content-Type. Browser
header guards filter forbidden names, including Content-Length, and no-CORS
headers as usual when `web_fetch_browser_rules` is enabled. An explicit
`Accept-Language: *` survives. A missing field stays absent.

| Header | Rust host action when sending HTTP in any runtime |
| --- | --- |
| Accept | Preserve an explicit value. For an ordinary fetch, add `*/*` when absent. |
| Accept-Language | Preserve an explicit value. When absent, apply the language preferences and privacy policy for the fetching realm. |
| User-Agent | Preserve an allowed explicit value. When absent, supply the host's user-agent identity according to its network policy. |
| Content-Length | Set the decimal byte length for a known-source body, including zero for an empty supplied body. Send zero for a bodyless POST or PUT. Other bodyless requests need no length. A stream source has unknown Fetch length even when buffered locally. Use the HTTP stack's streaming framing and avoid conflicting lengths or transfer codings. |

Apply these defaults to the outgoing request, after deciding CORS preflight
from the guarded author headers and body source. The host also owns protocol
framing, authority/Host, origin, referrer, cookies and credentials as
applicable. Non-HTTP scheme handlers can use their own representation.
Content-Length belongs at this stage because Request construction can
precede transport selection or streaming. A known-source upload's Vec
gives its encoded length directly. If browser header guards are disabled,
recompute HTTP framing even when the page supplied a length. [Fetch HTTP-network-or-cache algorithm](https://fetch.spec.whatwg.org/#http-network-or-cache-fetch).

The JavaScript hook receives the engine defaults in every runtime variant.
Both transports construct a private Request with its own header list. The
public Request passed to fetch, its original input and its clones expose
only their Request headers before, during and after dispatch. A regression
compares those observations with Node.

### Scheduling and remaining policy

`FetchRequest.priority: FetchPriority` carries `Auto`, `High` or `Low` in
the records passed to `stream_fetch_upload` and `start_fetch`. Invalid hints throw during Request construction
and reject fetch. A clone copies the internal request. The Request constructor
copies the input's **internal priority**. The author-facing hint starts at
`auto` unless supplied in the new init. This engine has no internal scheduler
priority. In particular, use `fetch(req, {priority: "high"})` to select high
at dispatch. The host chooses actual scheduling. [Request constructor](https://fetch.spec.whatwg.org/#dom-request).

The engine still enforces its 64 KiB per-realm keepalive quota and serves
data/blob responses locally. The host can veto local access and select
additional document schemes. Network response integrity remains the
transport's responsibility.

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
live, and collection of a child that registered a URL. Both transports verify nonempty integrity metadata after any
local access check and before exposing a Response. The engine hashes the
decoded data bytes or selected blob range using the same Rust SHA-2 library
as Web Crypto, independently of whether Web Crypto is exposed. It selects
SHA-512, SHA-384 or SHA-256 in descending strength and accepts any matching
digest at that strength. Unknown algorithms and malformed tokens are ignored. A syntactically valid
expression with a different digest is a mismatch at its algorithm’s strength.
A response with body bytes passes when no recognized token remains.
Mismatch, or a null response body with nonempty metadata (including HEAD),
rejects with TypeError. An empty body with a stream hashes as zero bytes.

The private `ferroscript:fetch/integrity` import is provided by the normal
engine linker. It borrows immutable Blob parts in order and hashes them once
without flattening the body or reading the Response stream. Verification runs
synchronously on the Store thread. It charges metadata bytes, and charges the
body size before hashing when a supported digest is present. Empty metadata
makes no verification call. No digest state, table or hashing work is created
at startup. [Subresource Integrity](https://www.w3.org/TR/sri/#response-verification-algorithms).

## 6. Body transport and budget

The new public types and entry points are in `ferroscript::embedding`.

```rust
// Host trait methods
fn start_fetch(&mut self, realm: RealmId, id: FetchId, request: FetchRequest) -> bool;
fn fetch_event(&mut self, realm: RealmId, id: FetchId, event: FetchEvent);
fn fetch_upload_limit(&self, realm: RealmId) -> usize;
fn fetch_snapshot_limit(&self, realm: RealmId) -> Option<usize>;
fn stream_fetch_upload(&self, realm: RealmId, request: &FetchRequest) -> bool;
fn fetch_upload_event(&mut self, realm: RealmId, id: FetchId, event: FetchUpload);
fn allow_fetch_scheme(&self, realm: RealmId, scheme: &str) -> bool;
fn allow_local_fetch(&self, realm: RealmId, url: &str) -> bool;
fn fetch_base_url(&self, realm: RealmId) -> Option<String>;
fn allow_cross_realm_blob_fetch(&self, realm: RealmId, url: &str, owner: RealmId) -> bool;

pub fn pull_fetch_upload<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    id: FetchId,
    credit: usize,
) -> wasmtime::Result<bool>;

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
duplex, priority (`FetchPriority`), body (`Option<Vec<u8>>`), streaming_body (`bool`) and
body_source_is_stream (`bool`). Existing public field types are preserved.
Code that constructs or exhaustively destructures FetchRequest must account
for the new field. Return true to accept a ticket or false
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

### Request metadata

Use `FetchRequest.body_source_is_stream` when determining whether a CORS
fetch requires preflight. It is true for a non-null body extracted from a
ReadableStream, including when the engine buffers the upload into a Vec.
It is already set when `stream_fetch_upload` is called. That callback chooses
how to deliver the bytes, and its choice sets `streaming_body`.

An absent body, string, BufferSource, Blob, FormData or URLSearchParams gives
false. Reading a known-source Request's `.body` getter only exposes its stream.
Cloning copies the body's source even when it tees the stream. Passing that
stream itself as a fresh `init.body` does extract a stream body and gives true.
These cases follow the Fetch algorithms for extraction and cloning.
[Body extraction](https://fetch.spec.whatwg.org/#concept-bodyinit-extract)
and [body cloning](https://fetch.spec.whatwg.org/#concept-body-clone).

Both changes reuse the existing dispatch import. The scheme hook borrows a
slice of the decoded URL, and the source flag comes from the existing upload
operation. These decisions reuse the owned request record and require no
additional host crossing, wire bytes, payload copy or scheme cache.

The bridge encodes request metadata into one packed guest array. Rust borrows
its bytes while GC is excluded and decodes directly into the public owned
fields. The little-endian format starts with a header-string count and a
flags byte carrying keepalive and priority. Ten length-prefixed UTF-8 strings carry URL, method, mode,
credentials, cache, redirect, referrer, referrer policy, integrity and duplex.
Normalized header names and values follow in pairs. Each length is a u32.
The body travels separately. Buffered stream reads retain these decoded
fields until the start succeeds or the read ends in failure.

A head starts with a kind/redirect/URL bitfield and a u16 status, followed by
length-prefixed status text, optional URL and header pairs. Rust reserves the
exact encoded size once. The guest validates the decoded fields and constructs
the immutable Headers in the destination realm. Small ASCII fields can share
the head array. Larger arrays are shared only for fields occupying at least
one quarter of their storage. Both directions avoid JSON and formatting a
whole JavaScript record as a string.

### Snapshot and upload quotas

The selected Rust transport has two independent policies. A document can
permit a standalone Request or Response of N bytes while imposing a smaller
limit on network uploads. `fetch_snapshot_limit(realm)` returns the maximum
encoded size for bodies supplied to the constructors. Its default is
`None`. Existing bodies can still be passed around, inspected, or cloned
without creating a new snapshot. Streams acquire no constructor payload
storage. `fetch_upload_limit(realm)` bounds fully buffered network bodies
and defaults to zero. Finite quotas are clamped to the signed 32-bit guest
buffer limit (2,147,483,647 bytes). For a direct HTTP(S) fetch with a live signal both
applicable limits must pass. A pre-aborted fetch follows ordinary constructor
validation and then rejects with the signal's reason.

The checks use the actual view range, scalar UTF-8 length, percent escapes,
multipart framing, normalized line endings, escaped names, filenames and file
sizes. An excessive snapshot throws TypeError before allocating encoded
payload storage. Author getters, author string conversions, rope flattening
and the producer's own stream queue have their own allocation costs.

| Body supplied by the page | Payload traffic through delivery to Rust |
| --- | --- |
| String | The constructor retains an immutable USVString. ASCII copies once into the host Vec. Latin-1 and UTF-16 encode directly into that Vec. A lone surrogate can require a well-formed string replacement of up to two bytes per input code unit during Web IDL conversion. |
| ArrayBuffer view | A standalone constructor copies its live N bytes once for isolation, then dispatch copies N bytes into the Vec. Direct HTTP(S) fetch snapshots the range in the host Vec in one copy. |
| ArrayBuffer | Same counts as a view over the whole buffer. Holding a 16 MiB caller buffer and a standalone Request needs up to 32 MiB of payload. Dispatch can add a 16 MiB host Vec. |
| Blob or File | The constructor shares immutable parts. Dispatch gathers their exact packed or linear ranges once into the Vec, including slices and multipart Blobs. |
| FormData | The constructor writes escaped multipart headers and normalized text directly into their snapshot parts. ASCII text can share suitable backing storage. Files share their immutable parts. Dispatch copies every serialized byte once from these ranges into the Vec. For N total bytes with F bytes of file data, the multipart snapshot owns at most N−F encoded payload bytes plus part descriptors and its content type. |
| URLSearchParams | The constructor sizes the percent-encoded fields, then writes one exact-size snapshot including separators. Dispatch copies this array into the Vec once. |
| Buffered ReadableStream | Each received range copies once into bounded guest pages, then once from those pages into the host Vec. A materialized known-source body uses this path and arrives in one buffer. |
| Incremental ReadableStream | Each received byte copies once into host-owned chunk storage. Credit smaller than the chunk splits that storage by reference. A BYOB producer can write directly into the supplied view. A byte controller serving already queued bytes to a BYOB view can perform a separate Streams-level copy. |

Immutable metadata is separate from payload traffic. Large mutable buffers
can use the runtime's linear allocator. Neither a linear snapshot nor a
multipart snapshot needs a contiguous guest staging buffer at dispatch.

### Proposal for large known-source uploads

The Rust transport charges the entire encoded body through `runtime_charge`
before copying it into a host Vec in the `start` import. A 100 MiB body
therefore exceeds a 32 MiB per-turn transfer allowance even when the
document has room under its 256 MiB in-flight limit. The incremental
ReadableStream path already transfers bounded chunks as the host grants
credit.

One option is a separate host charge for a known-source upload. Give the host
the realm and exact encoded byte count before the copy, and default to the
current `runtime_charge` behavior. An opting-in host could check interruption
and reserve the bytes against the document's upload allowance. For a hard
aggregate cap, the reservation would need to survive the copy and move with the
accepted request into the network task. A failed copy or refused dispatch
would release it immediately, and an accepted request would release it when
the task frees the body. Metadata would still use the ordinary turn charge.
This keeps the single copy or encode into the final Vec and lets a 100 MiB
body use 100 MiB of the in-flight allowance. It still allocates the full Vec
and processes every byte in one turn.

Another option is to extend pull credit to known sources. Retain the body
snapshot and a cursor, then copy or encode the next slice on each grant.
This bounds work and host chunk storage across turns, provided the host
also bounds its own queue. At 64 KiB per grant, a 100 MiB payload needs at
least 1,600 grants. The engine would have to retain snapshots while waiting
for credit, track offsets across multipart parts and UTF-8 encoding, and
clean up the new state on failure, abort and retirement. Mutable inputs
would need a private snapshot before returning from `fetch()` to preserve
their bytes. The source would keep its known-source metadata for CORS
and redirects.

Prefer the separate charge when the host can tolerate a large synchronous
copy and is trying to enforce an aggregate upload allowance. Use pull
credit when the host also needs to bound work per turn. These options
leave the existing constructor and per-request upload limits in place.

### Buffered and incremental streams

With the default policy the runtime reads a stream to EOF using the realm's
upload quota. Every incoming Uint8Array is checked before it is copied.
Packed guest pages begin at up to 1 KiB or the incoming chunk size and grow
to at most 64 KiB, always within the remaining budget. The consumer holds
at most the quota plus the current source chunk. EOF moves the initialized
ranges into one exactly reserved Vec and invokes `start_fetch`. Failure and
excess reject with TypeError. Abort cancels the source with the signal's
exact reason. Retirement detaches the pages and silently discards pending
reads. The provisional ticket owns the decoded metadata until dispatch.

To opt in per request, return true from `stream_fetch_upload` for the
normalized metadata. The hook is called only for a body whose source is a
stream. Known sources use buffered delivery. `start_fetch` then receives
`streaming_body == true` and `body == None` before any transport read.
A script supplying a ReadableStream in RequestInit must specify
`duplex: "half"`. The embedder can answer before EOF.

Between turns call `pull_fetch_upload` with 1 through 65,536 bytes and perform
the ordinary job checkpoint. There can be one outstanding credit per ticket.
Each credit yields at most one nonempty `FetchUpload::Chunk(bytes::Bytes)`,
or `End` or `Failed`. A smaller chunk consumes the credit. Grant another
credit to observe EOF. Source errors reject the fetch with TypeError. An
invalid or overlapping grant returns an error. A closed or stale upload
returns `Ok(false)`. When a previous chunk has an undelivered suffix the
callback can run inside the Rust pull call without entering Wasm.

Byte streams receive a BYOB view sized to the credit. A default stream can
return an arbitrarily sized object from one read. For incremental uploads
its Uint8Array must fit the 64 KiB chunk bound. A larger chunk or a shared
view fails the upload and cancels the source with TypeError. Buffered mode
accepts larger chunks within its configured upload limit. The transport
retains at most one copied original chunk outside the GC heap. A small view
over a huge buffer transfers only the view's live bytes. New transport reads
require credit. The host can enforce a total transfer budget by granting
credit only for the remaining allowance and delivering a network error to
terminate an unfinished request. A source's independent high-water mark can still prefill
its own queue. Charge chunk allocations through `runtime_charge` and budget
any Bytes retained by the network service independently.

An early response head cancels the unread upload with AbortError. An early
network failure cancels it with TypeError. Signal abort reports
`FetchEvent::Aborted` and forwards the exact signal reason to the page.
Retirement reports `Retired`, closes the private reader, clears queued
requests and discards partial credit without calling the source or resolving
the retiring document's promises. No completion is needed for these tickets.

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
algorithm, silently detaches upload readers and removes weak body watches. It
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

## Round five measurements

These paired runs compare `c70e5732` with the implementation at `5c6bb18f`,
before Script hosts took over default headers. The
Browser fixture uses the same warmed consumer, producers and sizes as the
Script transfer diagnostic below. The allocator counts cover the call and
job drain. They exclude the diagnostic's output conversion and census,
which gives one fewer counted Rust allocation than the historical table.
The measurements exclude work in the embedder’s HTTP stack. Every value with an arrow is before → after.

| Runtime | Transfer | Transport | Guest objects | Guest bytes | Rust allocations | Rust bytes | Crossings | Payload bytes copied |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Browser | Download, 1 KiB | JS hook | 125 | 7,960 → 7,968 | 3 | 168 | 0 | 1,024 |
| Browser | Download, 1 KiB | Rust | 119 → 97 | 6,936 → 6,112 | 19 → 12 | 290 → 100 | 2 | 1,024 |
| Browser | Download, 16 MiB | JS hook | 26,120 | 17,702,808 → 17,702,816 | 5 | 216 | 0 | 0 |
| Browser | Download, 16 MiB | Rust | 14,520 → 14,494 | 17,282,208 → 17,281,264 | 22 → 15 | 370 → 180 | 515 | 16,777,216 |
| Browser | Upload, 1 KiB | JS hook | 239 | 12,160 → 12,168 | 1 | 8 | 0 | 2,048 |
| Browser | Upload, 1 KiB | Rust | 144 → 114 | 6,752 → 5,568 | 22 → 13 | 1,394 → 1,138 | 4 | 1,024 |
| Browser | Upload, 16 MiB | JS hook | 9,126 | 17,109,376 → 17,109,384 | 2 | 24 | 0 | 0 |
| Browser | Upload, 16 MiB | Rust | 12,229 → 12,208 | 17,215,072 → 17,214,272 | 278 → 271 | 16,777,704 → 16,777,514 | 516 | 16,777,216 |
| Script | Download, 1 KiB | JS hook | 123 | 7,896 → 7,904 | 3 | 168 | 0 | 1,024 |
| Script | Download, 1 KiB | Rust | 119 → 123 | 6,936 → 7,072 | 19 | 290 | 2 | 1,024 |
| Script | Download, 16 MiB | JS hook | 26,120 → 26,122 | 17,702,808 → 17,702,880 | 5 | 216 | 0 | 0 |
| Script | Download, 16 MiB | Rust | 14,518 → 14,522 | 17,282,144 → 17,282,280 | 22 | 370 | 515 | 16,777,216 |
| Script | Upload, 1 KiB | JS hook | 237 → 240 | 12,096 → 12,248 | 1 | 8 | 0 | 2,048 |
| Script | Upload, 1 KiB | Rust | 146 | 6,808 → 6,824 | 22 | 1,394 | 4 | 1,024 |
| Script | Upload, 16 MiB | JS hook | 9,122 → 9,123 | 17,109,248 → 17,109,336 | 2 | 24 | 0 | 0 |
| Script | Upload, 16 MiB | Rust | 12,225 → 12,229 | 17,214,944 → 17,215,080 | 278 | 16,777,704 | 516 | 16,777,216 |

The Browser Rust path skips transport header synthesis and sends a shorter
metadata record, while every path uses the same body representation and crossing
count as before. The remaining small guest-byte increases on the other
paths include the additional Request field. These figures measure the
whole transfer and do not attribute each temporary allocation to a field.

### Empty runtime

Median of three fresh processes per configuration, using the same optimized
test profile and mark-compact collector on both revisions. The counter
measures user-mode instructions on the calling thread during
`fs_runtime_start` and, for Browser, `page_init`. RssAnon is the increase
over that same interval. Compilation, linking and instantiation precede
the interval. The guest heap is occupied bytes before collection.

| Runtime | Transport | Instructions | RssAnon increase (KiB) | Occupied guest bytes | Native guest text bytes |
| --- | --- | ---: | ---: | ---: | ---: |
| Script | JS hook | 4,523,383 → 4,530,673 | 564 | 505,024 → 506,096 | 7,282,688 → 7,286,784 |
| Script | Rust | 4,533,072 → 4,536,013 | 564 → 568 | 506,552 → 507,088 | 7,360,512 → 7,364,608 |
| Browser | JS hook | 4,493,729 → 4,492,810 | 556 | 496,376 → 494,856 | 7,213,056 → 7,217,152 |
| Browser | Rust | 4,484,471 → 4,498,831 | 556 → 564 | 494,544 → 497,568 | 7,290,880 |

## Round three transfer measurements

The diagnostic warms the same Script consumer and runs the measured call with
the mark-compact collector and zero collections. Counts cover temporary Wasm
GC allocations. Rust calls and requested bytes come from the repository's
global allocator probe in a separate instrumented test build. They include
Wasmtime bookkeeping and exclude reserved mappings. The 1 KiB download
consumer also copies 1,024 bytes to return independent `bytes()` storage.
The large runs use 256 chunks of 64 KiB. The JavaScript producer/consumer
uses the built-in hook entirely inside Wasm.

| Direction and payload | Transport | Crossings | Guest allocations | Guest bytes | Rust allocator calls | Rust bytes requested | Payload bytes copied |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Download, 1 KiB | JS hook | 0 | 123 | 7,896 | 4 | 392 | 1,024 |
| Download, 1 KiB | Rust | 2 | 119 | 6,936 | 20 | 514 | 1,024 |
| Download, 16 MiB | JS hook | 0 | 26,120 | 17,702,808 | 6 | 440 | 0 |
| Download, 16 MiB | Rust | 515 | 14,518 | 17,282,144 | 23 | 594 | 16,777,216 |
| Upload, 1 KiB | JS hook | 0 | 237 | 12,096 | 2 | 232 | 2,048 |
| Upload, 1 KiB | Rust | 4 | 142 | 6,688 | 23 | 1,618 | 1,024 |
| Upload, 16 MiB | JS hook | 0 | 9,122 | 17,109,248 | 3 | 248 | 0 |
| Upload, 16 MiB | Rust | 516 | 12,225 | 17,214,944 | 279 | 16,777,928 | 16,777,216 |

The previous 1 KiB Rust response used 164 guest allocations, 9,472 guest bytes
and 23 Rust allocator calls. The current path uses 119, 6,936 and 20. The
small JS upload copies the caller's view into its Request and copies again
when its handler reads the Blob stream. The Rust direct upload uses its final
Vec as that snapshot. Both 16 MiB upload producers supplied 256 fresh
Uint8Arrays from a default stream. The JS receiver read those same chunks.
The Rust receiver took ownership of the copied bytes. The Rust allocations
for that run include its 256 independently owned payloads.

On this 64-bit build the lazy Store fetch state occupies 64 bytes, a ticket
entry 72 bytes, optional incremental reader bookkeeping 40 bytes and a
FetchRequest 296 bytes. Tree nodes, GC roots, strings, byte storage, network
queues and allocator capacity are additional. The Rust numbers in the table
measure requested heap bytes rather than resident memory.

The Rust download protocol uses start and Complete, or start, head, 256 pulls,
256 chunks and EOF. The small Rust upload uses a constructor-quota query,
an upload-quota query, start and Complete. The large Rust upload uses start,
257 grants, 256 chunks, one EOF and Complete. Each row counts transport and
quota crossings. Job checkpoints, measurement calls and GC notices are
outside that count.

The mixed worker loop runs with 1,000 and 10,000 requests in separate Stores.
Each run splits evenly across buffered success, network error, abort before
head, collection of an unread streamed response and abort after one uploaded
chunk. It checks terminal notifications and an empty ticket table. After
collection and job draining, both Stores held **506,872 live guest bytes**
in the final mark-compact run. The full library run also reached identical
occupancy in the two Stores (506,952 bytes before the final metadata and
keepalive allocation changes). The Browser retention test retires a child with a
pending upload read, an unread response, a pending head and a blob URL.
The GC realm census finds only its parent after retirement.

## Round three empty-runtime startup

The startup probe prepares, compiles and instantiates the shared runtime before
enabling instruction counters. It measures `fs_runtime_start` and Browser
`page_init`, with all Fetch prerequisites enabled and no author use. RssAnon
is the change across this interval in /proc/self/status. Each entry is the
median of three fresh processes. Both revisions used the same engine profile.
Fetch classes, body storage and per-ticket state materialize on first use.

| Runtime and transport | Startup instructions, base → current | RssAnon increase, KiB | Occupied guest bytes | Native text bytes |
| --- | ---: | ---: | ---: | ---: |
| Script, JS hook | 7,430,777 → 7,423,686 | 592 → 604 | 468,808 → 467,016 | 7,897,088 → 7,921,664 |
| Script, Rust | 7,413,347 → 7,431,629 | 600 → 600 | 465,080 → 467,800 | 7,954,432 → 7,991,296 |
| Browser, JS hook | 7,376,389 → 7,365,040 | 596 → 600 | 455,320 → 450,472 | 7,823,360 → 7,839,744 |
| Browser, Rust | 7,360,825 → 7,374,287 | 600 → 600 | 449,592 → 452,592 | 7,880,704 → 7,913,472 |

The base is f11661b3. For native Fetch the measured startup instruction
changes were +0.25% in Script and +0.18% in Browser. Both RssAnon medians
stayed at 600 KiB. The pre-GC occupied heap grew by 2,720 and 3,000 bytes,
respectively, and native text grew by 36 and 32 KiB. The measurements include
fixed runtime metadata. Tickets, snapshot storage, and upload readers are
created on use. The probe does not attribute the fixed heap difference to
individual objects. RssAnon varied by up to 56 KiB among the Browser Rust
samples. One base Script JS sample released about 16 MiB of anonymous memory
during the interval. Its other two samples both measured +592 KiB.

## Verification

### Worker header correction

All 698 active library tests and 906 JavaScript regressions passed. The
Script Store regression checks the exact Rust header list for two POSTs.
A bodyless POST yields an empty list. An explicit `Accept-Language: *`
with an empty string body yields that header and the inferred Content-Type.

The default JavaScript-hook build also compiles the shared header guard.
Simplifying it reduced the Wasm code section of the header-visibility
fixture by 87 bytes against `5c6bb18f`. The gate rerun against
`main-0c8afd0f-ferroscript` passed 53 of 54 metrics. RayTrace's best
score fell from 6,014 to 4,943 (−17.8%) with byte-identical Wasm and
886,075,881 → 886,075,052 fixed-work instructions.

### Round five

The full library passed 697 active tests with 33 ignored. All 906 JavaScript
fixtures and 29 CLI tests passed. Node 24.16.0 supplied the SHA-2 vectors and
the exact output of the header-visibility and local integrity fixtures.
Browser Rust tests also cover invalid metadata mixed with a valid hash,
equally strong alternatives, admission with no recognized hash, rejection
on mismatch, header guards and priority reconstruction.

The full performance gate against `target/main-0c8afd0f-ferroscript` failed
one of 54 metrics. RayTrace scored 5,096 → 4,543 (−10.9%, best of five).
All seven measured Wasm modules were byte-identical. The RayTrace driver
executed 886,092,084 → 886,085,278 instructions. Splay and all compile,
instruction, memory and size checks passed.

A focused RayTrace control used the same binaries, Wasm, CPUs and 8 MiB
heap, with a separate warm-up per binary and 12 timed pairs in rotating
order. Best scores were 6,062 → 6,105 (+0.7%) and medians were
5,890.5 → 5,825.5 (−1.1%). The gate-sized slowdown did not repeat.
The branch passed `python3 scripts/agents.py check --path .`.

### Round four

All 696 active library tests, 904 JavaScript regressions and 29 CLI tests
passed. Against `main-0c8afd0f-ferroscript`, all 54 performance-gate metrics
passed at 5% score, 15% compile-time and 2% size budgets. The measured Wasm
modules were byte-identical. Splay scored 5,916 against the reference's 5,876.

The Browser regressions exercise a child realm's file base, a borrowed fetch,
a custom scheme with an HTTP-blocked port, default refusal, upload limits,
abort, retirement and an opaque response. The upload cases compare known
sources, cloned bodies, an explicitly supplied stream and both delivery
modes. Script tests exercise both transports with browser header rules on.

For the allocation census, run the ignored `host_fetch_transfer_costs` test
with `FERROSCRIPT_GC=mark-compact`. A run with the default collector collected
during the 16 MiB transfer and invalidated its census. With mark-compact,
seven of the eight guest allocation counts and byte totals matched the
round-three table exactly, including the 1 KiB Rust download at 119 objects
and 6,936 bytes. The 1 KiB Rust upload measured 146 objects and 6,808 bytes
(previously 142 and 6,688). No additional payload copy or host crossing is
needed. The 16 MiB Rust upload measured 12,225 objects and 17,214,944 bytes.

### Round three

The library passed 692 tests and ignored 33, the JavaScript suite passed all
904 scripts, and the CLI passed all 29 tests. The final focused Fetch run
passed all 12 tests including the normally ignored transfer diagnostic. It
ran after the normalized-URL and keepalive allocation changes. The branch
passed `python3 scripts/agents.py check --path .`. Test262 was excluded.

The full performance gate ran against `target/main-f11661b3-ferroscript`
with 5% score, 15% compile-time and 2% size budgets. Splay's best-of-five
wall-clock score was the single failing metric (6,446 → 5,625, −12.7%).
Its median was 5,672 → 5,607 (−1.1%). Its Wasm was byte-identical, and its
execution count changed from 664,358,775 to 664,358,885 instructions. Every
workload produced byte-identical Wasm. All instruction, compile-time,
output-size and compile-memory checks passed. In a separate timed Splay-only test with one warm-up
and 12 interleaved samples per binary, best scores were 6,446 → 5,631 and
medians were 5,729 → 5,578. The .text sections of the cached native guest
modules were also byte-identical. A three-way control measured best scores
of 6,413 for the supplied reference, 6,462 for f11661b3 rebuilt in this
worktree before the edits and 5,667 for the candidate. A diagnostic build
then toggled registration of the private Fetch imports while running that
same Splay module. Best scores were 5,615 with registration and 5,634
without it. Removing the registrations did not recover the difference.
After removing the diagnostic switch and rebuilding, eight rotating-order
Splay samples gave best scores of 5,704 for the supplied reference, 5,640
for the original gate candidate and 5,670 for the rebuild of the same source.
The reference itself varied substantially across these runs. The cause of
the difference remains open. The single full gate run failed.
