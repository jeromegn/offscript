# Web Platform APIs

JavaScript-mode programs in Offscript (`.js`, `.mjs` and `.ts --mode js`) get a
broad set of Web Platform globals: Fetch, Streams, Web Crypto, URL, Encoding,
events and timers, `Intl`, `Temporal` and the `WebAssembly` JS API. They are
implemented inside the Wasm GC runtime, with Rust host services where they
help (compression, cryptography, ICU4X data, Wasm compilation). Nothing is
loaded from JavaScript polyfill files at run time, and no external JavaScript
engine is involved.

The strict native TypeScript mode ([`native-typescript.md`](native-typescript.md))
does not use these APIs. For Node.js built-ins on top of them, see
[`node-compat.md`](node-compat.md); for measurements, see
[`benchmarks.md`](benchmarks.md); for capability lockdown and
resource controls, see [`security.md`](security.md).

- [Zero-unused-cost linking (`--web-linking`)](#zero-unused-cost-linking---web-linking)
- [API surface](#api-surface)
- [`JavascriptOptions` and embedder hooks](#javascriptoptions-and-embedder-hooks)
- [Web Platform Tests coverage](#web-platform-tests-coverage)
- [Known boundaries](#known-boundaries)

## Zero-unused-cost linking (`--web-linking`)

Web APIs are organized into groups (URL, Streams, Fetch, Crypto, timers, and
so on). Each group's constructors are installed as lazy native accessors, so
an unused global costs neither construction time nor heap at startup.

When `offscript compile` builds a **whole program** (the default for
JavaScript), it also removes the groups the program can never reach.
`--web-linking` chooses how that is decided:

| Policy | Behavior |
| --- | --- |
| `names` (default) | Keep a group only if the program names one of its globals, through an identifier, a property name or a constant string. |
| `conservative` | Keep the earlier, conservative global-capability proof and its fallbacks. |
| `all` | Carry every group that the `JavascriptOptions` fields permit. |

```sh
offscript compile app.js -o app.wasm                       # --web-linking names
offscript compile --web-linking all app.js -o app.wasm     # every enabled group
```

`--web-linking` applies only to whole-program JavaScript compiles. Programs
linked against the shared runtime (`offscript run`'s default, or
`compile --link runtime`) use the runtime compiled once per build, which
carries every group enabled for its variant.

### Runtime variants

`offscript::units::Variant` selects public defaults:

| Variant | Used by | Defaults |
| --- | --- | --- |
| `Variant::Script` | `offscript run`, `compile`, `serve`, and `compile_javascript*` | Every group on |
| `Variant::Browser` | Sandboxed browser pages | Pure computation APIs on (codecs, URL, Streams, clone, Crypto, `WebAssembly`); the embedder supplies its own event loop, timers, Fetch and window facilities |
| `Variant::Test262` | The conformance runner | Optional web groups off |

## API surface

### Fetch, files and forms

| API | Notes |
| --- | --- |
| `fetch`, `Request`, `Response`, `Headers` | Full body mixin (`text`, `json`, `arrayBuffer`, `bytes`, `blob`, `formData`, streaming `body`). Server header guards by default; `web_fetch_browser_rules` opts into browser header guards, opaque manual redirects and the keepalive quota. |
| `Blob`, `File` | Immutable native part lists; `stream()`, `slice()`, `text()`, `arrayBuffer()`. |
| `FormData` | Native `multipart/form-data` and URL-encoded codecs. |
| `URL.createObjectURL` / `URL.revokeObjectURL` | `blob:` URLs, fetched locally. |

`data:` and `blob:` URLs are always answered inside the runtime. Every other
request goes to the host transport, which owns network policy: in a Rust
embedder this is `Host::start_fetch` (request and response bodies stream in
64 KiB chunks, see [hooks](#javascriptoptions-and-embedder-hooks)). In the
CLI, `offscript serve` (an `http` build) supplies an outbound HTTP transport;
`offscript run` does not grant network access by default.

### WHATWG Streams and compression

| API | Notes |
| --- | --- |
| `ReadableStream` | Default and BYOB readers, `ReadableByteStreamController`, async iteration, `ReadableStream.from`, `tee`, `pipeTo`, `pipeThrough`. |
| `WritableStream`, `TransformStream` | With their default writers and controllers. |
| `ByteLengthQueuingStrategy`, `CountQueuingStrategy` | |
| `TextEncoderStream`, `TextDecoderStream` | Require both Streams and the text codecs. |
| `CompressionStream`, `DecompressionStream` | `gzip`, `deflate`, `deflate-raw` and `brotli`, implemented in pure Rust behind the default `web-compression` Cargo feature. |

### Web Crypto

`crypto`, `crypto.subtle` (`SubtleCrypto`) and `CryptoKey`, implemented in pure
Rust behind the default `web-crypto` Cargo feature (`crates/crypto-host`):

- `crypto.getRandomValues`, `crypto.randomUUID`
- Digests: SHA-1, SHA-256, SHA-384, SHA-512
- HMAC; AES-CBC, AES-CTR, AES-GCM, AES-KW
- Key derivation: HKDF, PBKDF2
- ECDSA and ECDH on P-256, P-384 and P-521; Ed25519; X25519
- RSA-OAEP, RSASSA-PKCS1-v1_5 and RSA-PSS with two-prime keys of 1024–8192 bits
- `importKey` / `exportKey` (raw, JWK, SPKI, PKCS #8), `wrapKey` / `unwrapKey`,
  `generateKey`, `deriveKey` / `deriveBits`

AES-GCM accepts IVs of 1–32 bytes.

### URLs and encoding

| API | Notes |
| --- | --- |
| `URL`, `URLSearchParams` | WHATWG URL parser with Unicode 17 IDNA. |
| `URLPattern` | Constructor, `test`, `exec` and `hasRegExpGroups`, on the engine's RegExp. |
| `TextEncoder` | `encode`, `encodeInto`. |
| `TextDecoder` | Native UTF-8 and UTF-16LE (streaming, `fatal`, `ignoreBOM`). Legacy encodings need an embedder-supplied fallback (`JAWSM.textDecoderFallback`). |
| `atob`, `btoa` | Forgiving base64 over binary strings. |

### Events, abort, cloning, timers and messaging

| API | Notes |
| --- | --- |
| `EventTarget`, `Event`, `CustomEvent` | Flat targets: no DOM tree, capture/bubble path or default actions. |
| `ErrorEvent`, `PromiseRejectionEvent`, `reportError` | Global `error`, `unhandledrejection` and `rejectionhandled` events on a worker-like global (`self`, `addEventListener`, `onerror`, ...). |
| `DOMException` | |
| `AbortController`, `AbortSignal` | `AbortSignal.abort`, `AbortSignal.timeout` and `AbortSignal.any`. |
| `structuredClone` | Same-agent clone with transferables (`ArrayBuffer`, `MessagePort`). Streams and non-serializable platform objects reject. |
| `MessageChannel`, `MessagePort`, `MessageEvent` | Same-realm delivery on the task queue. |
| `setTimeout`, `setInterval`, `clearTimeout`, `clearInterval` | Callable handlers only; string handlers throw `TypeError`. |
| `queueMicrotask` | Core runtime. |
| `performance` | `now`, `timeOrigin`, `toJSON` on a monotonic clock. |
| `navigator.userAgent` | A single product token. |
| `console` | `log`, `info`, `debug`, `warn`, `error`, `dir`, `dirxml`, `table`, `trace`, `assert`, `group*`, `count*`, `time*`. |

### `Intl` and `Temporal`

`Intl` is backed by [ICU4X](https://github.com/unicode-org/icu4x):
`Collator`, `DateTimeFormat`, `DisplayNames`, `DurationFormat`, `ListFormat`,
`Locale`, `NumberFormat`, `PluralRules`, `RelativeTimeFormat` and
`Segmenter`, plus the locale-sensitive `toLocaleString` / `localeCompare`
methods. Its implementation is partitioned (`src/intl_partition.rs`) so a
program loads only the services it uses. Two Cargo features add data:

- `intl-all-locales` carries every locale instead of the default set.
- `intl-segmenter-dictionaries` adds `Intl.Segmenter`'s word dictionaries and
  LSTM models (about 4 MB) for languages without spaces between words.

The default locale is fixed unless the embedder calls
`offscript::intl_use_system_locale()`.

`Temporal` implements the TC39 proposal (`Temporal.Instant`, `ZonedDateTime`,
`PlainDate`, `PlainTime`, `PlainDateTime`, `PlainYearMonth`, `PlainMonthDay`,
`Duration` and `Temporal.Now`) on [`temporal_rs`](https://github.com/boa-dev/temporal),
with time zones from the host's system TZif database through `jiff`.

### `WebAssembly` JS API

Programs can compile and run their own Wasm inside Offscript's Wasm:

- `WebAssembly.Module`, `Instance`, `Memory`, `Table`, `Global`, `Tag`,
  `Exception`, `validate`, `compile`, `instantiate`, and their streaming forms.
- Shared memories are backed by the same storage as `SharedArrayBuffer`, with
  zero-copy views.
- Wasm ES module integration for host-declared modules.
- JSPI (`WebAssembly.Suspending` / `WebAssembly.promising`) on `x86_64` Unix
  hosts. `aarch64` hosts run the standard API without JSPI's stack switching.
- `Host::allow_web_assembly(realm)` lets an embedder refuse author Wasm
  compilation per realm, even when the runtime includes the interface.

## `JavascriptOptions` and embedder hooks

`offscript::JavascriptOptions` decides which groups a program carries.
Boolean fields default to `true`. `Option<bool>` fields default to `None`,
which means "on for `Variant::Script`, off for `Variant::Browser`" (except
`web_assembly`, which is on for both);
`Some(true)` or `Some(false)` overrides both. `Variant::Test262` always omits
the optional groups.

| Field | Type | Group |
| --- | --- | --- |
| `web_linking` | `WebLinking` | Whole-program group selection (`Names`, `Conservative`, `All`) |
| `text_codecs` | `bool` | `TextEncoder`, `TextDecoder` |
| `web_exceptions` | `bool` | `DOMException` |
| `web_clone` | `bool` | `structuredClone` |
| `web_url` | `bool` | `URL`, `URLSearchParams` |
| `web_url_pattern` | `bool` | `URLPattern` |
| `web_streams` | `bool` | WHATWG Streams and queuing strategies |
| `web_crypto` | `bool` | Web Crypto (needs the `web-crypto` Cargo feature) |
| `web_events` | `Option<bool>` | `EventTarget`, `Event`, `CustomEvent` |
| `web_abort` | `Option<bool>` | `AbortController`, `AbortSignal` |
| `web_global_events` | `Option<bool>` | Global error/rejection events, `ErrorEvent`, `PromiseRejectionEvent`, `reportError` |
| `web_timers` | `Option<bool>` | `setTimeout`, `setInterval` and their `clear*` |
| `web_performance` | `Option<bool>` | `performance` |
| `web_navigator` | `Option<bool>` | `navigator.userAgent` |
| `web_messaging` | `Option<bool>` | `MessageChannel`, `MessagePort` |
| `web_headers` | `Option<bool>` | `Headers` |
| `web_blob` | `Option<bool>` | `Blob`, `File`, object URLs |
| `web_form_data` | `Option<bool>` | `FormData` |
| `web_fetch` | `Option<bool>` | `fetch`, `Request`, `Response` |
| `web_compression` | `Option<bool>` | Compression streams (needs `web_streams` and the `web-compression` Cargo feature) |
| `web_assembly` | `Option<bool>` | `WebAssembly` |
| `web_fetch_browser_rules` | `bool` (default `false`) | Browser header guards and redirect rules instead of server semantics |
| `host_fetch` | `bool` (default `false`) | Route `fetch` to the realm-aware Rust transport (`Host::start_fetch`) |
| `node_compat` | `bool` (default `false`) | The [Node.js layer](node-compat.md) |

Disabling a public group does not remove private algorithms another group
needs: for example, Streams keep their internal `AbortSignal` even with
`web_abort: Some(false)`.

```rust
use offscript::{JavascriptOptions, WebLinking};

let options = JavascriptOptions {
    web_linking: WebLinking::Names,
    web_assembly: Some(false),   // no author Wasm in this program
    web_fetch: Some(true),
    host_fetch: true,            // fetch goes to Host::start_fetch
    ..Default::default()
};
let artifact = offscript::compile_javascript_with_options(source, options)?;
```

### `Host` hooks

Embedders that own their Wasmtime `Store` implement
`offscript::embedding::Host` and call `offscript::embedding::link` on their
`Linker`. Every hook below has a default, so a host overrides only what it
grants:

| Hook | Default | Purpose |
| --- | --- | --- |
| `start_fetch(realm, id, request: FetchRequest) -> bool` | `false` (reject) | Begin a network fetch; answer later with `embedding::deliver_fetch(store, id, FetchReply::…)` (`Complete`, `Head`, `Chunk`, `End`, `NetworkError`) |
| `fetch_event(realm, id, event: FetchEvent)` | ignore | Flow control and lifecycle (`Pull`, `Aborted`, `Cancelled`, `Collected`, `Retired`) |
| `stream_fetch_upload(realm, &request) -> bool` | `false` | Stream request bodies instead of buffering; pull them with `embedding::pull_fetch_upload` |
| `fetch_upload_event(realm, id, event: FetchUpload)` | ignore | Upload progress |
| `allow_fetch_scheme(realm, scheme) -> bool` | `false` | Additional URL schemes a Browser host transport serves |
| `fetch_base_url(realm) -> Option<String>` | `None` | Base URL for relative requests |
| `fetch_upload_limit(realm) -> usize` | `0` | Maximum buffered upload size, checked before bytes are copied to the host |
| `fetch_snapshot_limit(realm) -> Option<usize>` | `None` | Maximum encoded size of a `Request`/`Response` body snapshot |
| `allow_local_fetch(realm, url) -> bool` | `true` | Check a local (`data:`/`blob:`) URL before it is read |
| `allow_cross_realm_blob_fetch(realm, url, owner) -> bool` | `false` | Fetch another realm's `blob:` URL |
| `allow_web_assembly(realm) -> bool` | `true` | Allow author Wasm compilation |
| `shared_memory_state()` | on-demand state | `SharedArrayBuffer` / `Atomics` agent state |

Related free functions in `offscript::embedding`:

- `enable_shared_memory(&mut store, runtime)` installs the
  `SharedArrayBuffer` / `Atomics` / shared `WebAssembly.Memory` contract.
- `set_shared_memory_can_block(store, false)` keeps `Atomics.wait` and timer
  draining from blocking an async (for example Tokio) host thread.
- `enable_crypto` installs the Web Crypto host service.
- `retire_fetches` drops a realm's outstanding fetches.

```rust
use offscript::embedding::{self, FetchId, FetchRequest, Host, RealmId, State};

struct Server { state: State, outbound: Vec<(FetchId, FetchRequest)> }

impl Host for Server {
    fn offscript(&self) -> &State { &self.state }
    fn offscript_mut(&mut self) -> &mut State { &mut self.state }
    fn runtime_charge(&mut self, _bytes: usize) -> wasmtime::Result<()> { Ok(()) }

    fn allow_web_assembly(&self, _realm: RealmId) -> bool { false }
    fn start_fetch(&mut self, _realm: RealmId, id: FetchId, request: FetchRequest) -> bool {
        // Hand the request to the event loop; it answers with embedding::deliver_fetch.
        self.outbound.push((id, request));
        true
    }
}
```

The embedder-facing JavaScript hooks on the private `JAWSM` object
(`setFetchHandler`, `setAbortTimeout`, `setPerformanceClock`, `setUserAgent`,
`webEventHooks`, `textDecoderFallback`) remain available to hosts that wire
these services in JavaScript instead.

## Web Platform Tests coverage

Offscript runs browser-free subsets of the
[Web Platform Tests](https://github.com/web-platform-tests/wpt) through small
original shims; the upstream tests are fetched into `target/` and are not
committed. These are selections, not full WPT certification. Recorded results:

| Selection | Result |
| --- | ---: |
| URL parser | 904 / 904 |
| URL setters | 284 / 284 |
| ToASCII | 87 / 87 |
| Percent encoding | 7 / 7 |
| IDNA | 2,668 / 2,675 (seven Unicode 18 cases) |
| URLPattern table | 369 / 369 |
| Core Streams (62 files) | 1,153 passes, 4 discrepancies with older expectations |
| Encoding Streams (11 files) | 98 passes, 16 failures (unsupported legacy codecs) |
| Global scope selection | 66 / 69 |
| Fetch Body selection (16 files) | 147 / 147 tests |
| `webmessaging/message-channels` | 37 / 37 assertions |
| `hr-time` (`basic`, `monotonic-clock`) | 7 / 7 assertions |
| Web Crypto `digest` | 116 / 116 |
| Web Crypto AES-GCM / AES-CBC / AES-CTR | 1,154 / 1,154; 82 / 82; 52 / 52 |
| Web Crypto ECDSA | 324 / 324 |
| `wasm/jsapi` | 1,163 passed, 86 feature/proposal failures |

Reproduce them with the tools under [`bench/web/`](../bench/web/):

```sh
python3 bench/web/web-platform/fetch-wpt.py
python3 bench/web/web-platform/conformance.py url        # or streams, encoding, global
python3 bench/web/web-crypto/wpt.py
python3 bench/web/web-fetch/wpt.py
python3 bench/web/web-assembly/wpt.py
```

Each group directory (`web-url`, `web-streams`, `web-compress`, `web-crypto`,
`web-fetch`, `web-global`, `web-assembly`) also holds throughput, memory and
presence-cost measurements.

## Known boundaries

These are intentional for a sandboxed, embeddable runtime: (see
[`security.md`](security.md) for the full threat model and controls)

- **No DOM.** There is no `document`, element tree, layout or rendering;
  `EventTarget` is flat. `Variant::Browser` embedders bridge their own
  document.
- **No OS threads for scripts.** There are no Workers; `MessageChannel` is
  same-realm, and there is no `BroadcastChannel` or window `postMessage`.
  Streams cannot be transferred.
- **Callable-only timers.** `setTimeout("code")` throws `TypeError`.
- **`performance` is a clock.** No marks, measures, timelines or navigation
  entries in the Web API (the Node.js layer's `perf_hooks` adds marks and
  measures).
- **The host owns the network.** Nothing reaches a socket unless the host
  transport grants it.
- **Legacy text encodings** need an embedder-supplied decoder.
