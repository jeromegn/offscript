# Web Platform APIs

JavaScript and TypeScript programs (`.js`, `.mjs`, `.ts`, `.mts`) get built-in
Web Platform globals implemented inside the Wasm GC runtime with pure-Rust host
services (compression, cryptography, ICU4X, Wasm compilation) and no runtime JS
polyfills. The experimental native TypeScript subset (`--mode native`,
[`native-typescript.md`](native-typescript.md)) does not use these APIs. See also
[`node-compat.md`](node-compat.md), [`benchmarks.md`](benchmarks.md), and [`security.md`](security.md).

## Web linking

Web API groups install as lazy native accessors (zero startup cost when
unused). For whole-program compiles (`offscript compile`), the
`--web-linking` option strips unreachable groups: `names` (default — keep groups named by identifier,
property, or constant string), `conservative` (global-capability proof), or
`all` (every group enabled in `JavascriptOptions`). Runtime-linked builds
(`offscript run`, `compile --wasm --link runtime`) share one cached runtime per
build.

`offscript::units::Variant` sets default group visibility:

| Variant | Used by | Defaults |
| --- | --- | --- |
| `Variant::Script` | `run`, `compile`, `serve`, `compile_javascript*` | All groups on |
| `Variant::Browser` | Sandboxed browser pages | Pure compute on (codecs, URL, Streams, clone, Crypto, `WebAssembly`); embedder provides event loop/timers/Fetch |
| `Variant::Test262` | Conformance runner | Optional web groups off |

## API surface & `JavascriptOptions`

In `offscript::JavascriptOptions`, `bool` fields default to `true` (except
`web_fetch_browser_rules`, `host_fetch`, `node_compat` which default to
`false`); `Option<bool>` fields default to `None` (on for `Script`, off for
`Browser`, except `web_assembly` which is on for both; `Some(bool)` overrides).
Disabling a public group preserves internal algorithms needed by other groups.

| Group | APIs & behavior | `JavascriptOptions` field | Feature / notes |
| --- | --- | --- | --- |
| Fetch | `fetch`, `Request`, `Response`, `Headers` (full body mixin, streaming `body`); `data:`/`blob:` handled locally | `web_fetch: Option<bool>`, `web_headers: Option<bool>`, `web_fetch_browser_rules: bool`, `host_fetch: bool` | Server guards by default; `host_fetch` routes to `Host::start_fetch` (64 KiB chunks). The CLI (`offscript run --node`, `serve`, and `offscript compile --node` executables) provides outbound HTTP through `offscript::embedding::HttpFetch`; library hosts deny it unless they grant it. |
| Files & forms | `Blob`, `File` (`stream`, `slice`, `text`, `arrayBuffer`), `URL.createObjectURL`/`revokeObjectURL`, `FormData` (multipart + URL-encoded) | `web_blob: Option<bool>`, `web_form_data: Option<bool>` | Immutable native part lists |
| Streams & compression | `ReadableStream` (default/BYOB, async iter, `from`, `tee`, `pipeTo`/`pipeThrough`), `WritableStream`, `TransformStream`, `*QueuingStrategy`, `TextEncoderStream`/`TextDecoderStream`, `CompressionStream`/`DecompressionStream` (`gzip`, `deflate`, `deflate-raw`, `brotli`) | `web_streams: bool`, `web_compression: Option<bool>` | Pure Rust (`web-compression`, default on) |
| Web Crypto | `crypto` (`getRandomValues`, `randomUUID`), `crypto.subtle`, `CryptoKey`: SHA-1/256/384/512, HMAC, AES-CBC/CTR/GCM (1–32 B IV)/KW, HKDF, PBKDF2, ECDSA/ECDH (P-256/384/521), Ed25519, X25519, RSA-OAEP/PKCS1-v1_5/PSS (1024–8192 b), import/export/wrap/unwrap/generate/derive | `web_crypto: bool` | Pure Rust (`web-crypto`, default on, `crates/crypto-host`) |
| URL & encoding | `URL`, `URLSearchParams` (Unicode 17 IDNA), `URLPattern`, `TextEncoder` (`encode`, `encodeInto`), `TextDecoder` (UTF-8, UTF-16LE), `atob`/`btoa` | `web_url: bool`, `web_url_pattern: bool`, `text_codecs: bool` | Legacy encodings via `JAWSM.textDecoderFallback` |
| Events, abort & clone | `EventTarget`, `Event`, `CustomEvent` (flat, no DOM), `DOMException`, `ErrorEvent`, `PromiseRejectionEvent`, `reportError`, `AbortController`/`AbortSignal` (`abort`, `timeout`, `any`), `structuredClone` (`ArrayBuffer`/`MessagePort` transfer) | `web_events`, `web_abort`, `web_global_events`: `Option<bool>`; `web_exceptions`, `web_clone`: `bool` | Worker-like global (`self`, `onerror`, ...) |
| Timers, messaging & misc | `setTimeout`/`setInterval`/`clear*` (callable-only), `queueMicrotask`, `MessageChannel`/`MessagePort`/`MessageEvent` (same-realm), `performance` (`now`, `timeOrigin`, `toJSON`), `navigator.userAgent`, `console` | `web_timers`, `web_messaging`, `web_performance`, `web_navigator`: `Option<bool>` | `queueMicrotask` & `console` are core runtime |
| `Intl` & `Temporal` | ICU4X `Collator`, `DateTimeFormat`, `DisplayNames`, `DurationFormat`, `ListFormat`, `Locale`, `NumberFormat`, `PluralRules`, `RelativeTimeFormat`, `Segmenter`; `Temporal` (`Instant`, `ZonedDateTime`, `Plain*`, `Duration`, `Now`) via `temporal_rs` + system TZif (`jiff`) | Always available (`src/intl_partition.rs` partitions `Intl`) | Optional Cargo features: `intl-all-locales`, `intl-segmenter-dictionaries` (~4 MB). Call `offscript::intl_use_system_locale()` for host locale. |
| `WebAssembly` | `Module`, `Instance`, `Memory` (zero-copy `SharedArrayBuffer`), `Table`, `Global`, `Tag`, `Exception`, `validate`/`compile`/`instantiate` (+ streaming), ES module integration, JSPI (`Suspending`/`promising` on `x86_64` Unix) | `web_assembly: Option<bool>` | Gate per realm with `Host::allow_web_assembly(realm)` |

Also: `JavascriptOptions::web_linking: WebLinking` (`Names` | `Conservative` | `All`) and `node_compat: bool` ([`node-compat.md`](node-compat.md)).

## Embedder hooks

Custom hosts implement `offscript::embedding::Host` and call
`offscript::embedding::link`, using the extended Wasmtime that Offscript
re-exports as `offscript::wasmtime`. All hooks below are defaulted, and network
access is denied until granted: implement `start_fetch` yourself, or delegate to
or wrap the CLI's `offscript::embedding::HttpFetch`.

| `Host` hook | Default | Purpose |
| --- | --- | --- |
| `start_fetch(realm, id, req: FetchRequest) -> bool` | `false` (reject) | Start network fetch; answer via `embedding::deliver_fetch(store, id, FetchReply::…)` (`Complete`, `Head`, `Chunk`, `End`, `NetworkError`) |
| `fetch_event(realm, id, FetchEvent)` | ignore | Flow control & lifecycle (`Pull`, `Aborted`, `Cancelled`, `Collected`, `Retired`) |
| `stream_fetch_upload(realm, &req) -> bool` / `fetch_upload_event` | `false` / ignore | Stream request bodies via `embedding::pull_fetch_upload` |
| `allow_fetch_scheme` / `fetch_base_url` | `false` / `None` | Extra Browser schemes / relative-URL base |
| `fetch_upload_limit` / `fetch_snapshot_limit` | `0` / `None` | Max buffered upload / encoded body snapshot bytes |
| `allow_local_fetch` / `allow_cross_realm_blob_fetch` | `true` / `false` | Policy for `data:`/`blob:` and cross-realm `blob:` URLs |
| `allow_web_assembly(realm) -> bool` | `true` | Allow or deny author Wasm compilation per realm |
| `shared_memory_state()` | on-demand | `SharedArrayBuffer` / `Atomics` agent state |

Free functions in `offscript::embedding`: `enable_shared_memory`,
`set_shared_memory_can_block(store, false)` (prevents `Atomics.wait`/timers from
blocking async hosts like Tokio), `enable_crypto`, `retire_fetches`. JS-level
hooks on private `JAWSM` (`setFetchHandler`, `setAbortTimeout`,
`setPerformanceClock`, `setUserAgent`, `webEventHooks`, `textDecoderFallback`)
are also available.

```rust
use offscript::embedding::{FetchId, FetchRequest, Host, RealmId, State};

struct Server { state: State, outbound: Vec<(FetchId, FetchRequest)> }
impl Host for Server {
    fn offscript(&self) -> &State { &self.state }
    fn offscript_mut(&mut self) -> &mut State { &mut self.state }
    fn runtime_charge(&mut self, _bytes: usize) -> offscript::wasmtime::Result<()> { Ok(()) }
    fn allow_web_assembly(&self, _realm: RealmId) -> bool { false }
    fn start_fetch(&mut self, _r: RealmId, id: FetchId, req: FetchRequest) -> bool {
        self.outbound.push((id, req));
        true
    }
}
```

## Web Platform Tests coverage

Browser-free WPT selections (not full WPT certification), fetched into `target/`
and run via [`bench/web/`](../bench/web/):

| Selection | Result |
| --- | ---: |
| URL parser / setters / ToASCII / percent-encoding | 904/904; 284/284; 87/87; 7/7 |
| IDNA / URLPattern | 2,668/2,675 (7 Unicode 18 cases); 369/369 |
| Core Streams (62 files) / Encoding Streams (11 files) | 1,153 pass (4 older-expect diffs); 98 pass (16 legacy-codec fails) |
| Global scope / Fetch Body (16 files) | 66/69; 147/147 |
| `webmessaging/message-channels` / `hr-time` | 37/37; 7/7 assertions |
| Web Crypto (`digest` / AES-GCM, CBC, CTR / ECDSA) | 116/116; 1,154, 82, 52 all pass; 324/324 |
| `wasm/jsapi` | 1,163 pass, 86 feature/proposal fails |

```sh
python3 bench/web/web-platform/fetch-wpt.py
python3 bench/web/web-platform/conformance.py url   # or streams, encoding, global
python3 bench/web/web-crypto/wpt.py                 # also web-fetch/wpt.py, web-assembly/wpt.py
```

## Known boundaries

Intentional sandbox boundaries (see [`security.md`](security.md)):

- **No DOM:** no `document`, layout, or capture/bubble; `EventTarget` is flat.
- **No script OS threads:** no Workers, `BroadcastChannel`, or stream transfer; `MessageChannel` is same-realm.
- **Callable-only timers:** `setTimeout("code")` throws `TypeError`.
- **Clock-only `performance`:** no marks/measures in the Web API (`node:perf_hooks` adds them).
- **Host-owned network & legacy codecs:** library hosts get no network unless they grant it; non-UTF-8/16LE decoders need `JAWSM.textDecoderFallback`.
