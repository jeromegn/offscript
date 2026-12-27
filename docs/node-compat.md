# Node.js Compatibility (`--node`)

The experimental `--node` flag adds Node.js globals and built-ins to
JavaScript and TypeScript scripts. It works with `offscript run`,
`offscript compile` for scripts and [`offscript serve`](http-runtime.md)
for Node HTTP servers.
See the [trust model](security.md) and [measurements](benchmarks.md).
`--node-compat` is accepted as an alias of `--node`.

`offscript run --node` checks TypeScript and compiles the initial script
or module loader up front. Eligible functions in loaded modules start in the
interpreter. Frequently called functions compile in the background, and
the HTTP listener can pick up the results between requests. Restarts can
reuse matching modules in the [private cache](../README.md#how-it-works).
Use `offscript run --node --link runtime server.js` for eager compilation.

## CLI and library access

| | CLI with explicit `--node` and `offscript compile --node` executables | Rust library (`offscript::embedding::Host`) |
| --- | --- | --- |
| `node_modules/` packages | Resolved natively in Rust (`package.json` `exports`/`imports`/`main`, ESM and static CJS) | `Host::load_module` (denied by default) |
| `node:fs` | Real host filesystem (`StdFs`) | `EACCES` until the embedder grants it |
| `node:dns` | Real resolver (`StdDns`) | `ENOTFOUND` until granted |
| `fetch` / `node:http` client | Real outbound HTTP (`HttpFetch`) | Rejected until granted |
| `node:http` server | `serve` owns one port. With `run --node` the app binds the port. | `handleFetch()` dispatches a Web Request in process |
| `process.env` / `cwd()` / `argv` | The process's own (`StdEnv`) | `[]` / `"/"` / `["node"]` |

Use the CLI for trusted programs. Library embedders can opt into, wrap or
replace the CLI's I/O hooks
(`offscript::embedding::{StdFs, StdDns, HttpFetch, StdEnv}`). For untrusted programs, also review [dynamic code, WebAssembly
and caching defaults](security.md#2-host-surface-offscriptembeddinghost).

## Enable & quickstart

Save this example as `path.mjs`. It uses a built-in module, so no package
installation is necessary.

```js
import { basename } from "node:path";
console.log(basename(process.argv[2]));
```

Run `offscript run --node path.mjs -- docs/guide.md`. It prints `guide.md`.
The arguments after `--` follow the executable and script path in
`process.argv`.

### More commands

```sh
offscript run --node cli.mjs -- Ada         # args after -- -> process.argv
offscript run --node app.ts                 # TypeScript 7, checked against NODE_COMPAT_DTS
offscript compile --node cli.ts -o ./cli    # single native executable; ./cli Ada
offscript compile --wasm --node app.mjs -o app.wasm   # Offscript Wasm GC module for offscript run
```

In Rust, set `JavascriptOptions { node_compat: true, ..Default::default() }`.
Complete `.d.ts` declarations for all globals and 48 modules (including
`Server#handleFetch`) are exported as `offscript::NODE_COMPAT_DTS`,
`offscript::node_compat_dts()`, and `offscript::target::NODE_COMPAT_DECLARATIONS`
(loaded automatically for TypeScript programs run with `--node`).

```js
// cli.mjs — fs, crypto, and socketless http.Server#handleFetch
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import http from "node:http";
import { createHash } from "node:crypto";

const file = join(process.cwd(), "greeting.txt");
writeFileSync(file, `hello ${process.argv[2] ?? "world"}\n`);
const body = readFileSync(file, "utf8");
console.log(body.trim(), createHash("sha256").update(body).digest("hex").slice(0, 12));

const server = http.createServer((req, res) => {
  res.setHeader("content-type", "text/plain");
  res.end(`${req.method} ${req.url}`);
});
const res = await server.handleFetch(new Request("http://local/status"));
console.log(res.status, await res.text());
```

## Serve an existing Node HTTP app

Save this as `server.mjs` and run `offscript serve server.mjs --workers 2`.
Visit <http://127.0.0.1:8000/>. Each worker calls `listen()` once during
startup. Offscript registers the callback and gives it the address of the
shared HTTP/1 listener.

```js
import { createServer } from "node:http";

const app = createServer((req, res) => {
  res.setHeader("content-type", "text/plain");
  res.end(`Hello from ${req.url}`);
});
app.listen(0, "127.0.0.1", () => {
  console.log(`http://127.0.0.1:${app.address().port}/`);
});
```

`--listen IP:PORT` overrides the address in the app. Port zero asks the OS
for a free port. Each worker sees the actual address through `server.address()`
and its own `HOST`, `HOSTNAME` and `PORT` environment values. Calling
`server.close()` shuts down the server. Offscript keeps unreferenced listeners
alive in this mode.

Use `offscript run --node server.mjs` when the app chooses the ports.
This path supports 16 listeners and 64 simultaneous connections. The default
host is loopback. A listener keeps the program alive until `close()` or
`unref()`. The transport applies a 30 second deadline while it can poll I/O.
Synchronous JavaScript can block all connections.

### Streaming and upgrades

Both CLI paths stream HTTP/1 bodies. Read `req` incrementally and respect
`res.write()` backpressure. When it returns false, wait for `drain` before
sending more. Use `res.flushHeaders()` to send headers before the first
chunk. The bridge transfers up to 64 KiB at a time. Set application limits
for uploads and avoid collecting an entire request in memory.

To attach a WebSocket server, pass your HTTP server to a package such as
`ws`. The package handles the protocol using the server's `upgrade` event
and duplex socket. Bytes read ahead arrive on the socket's first `data`
event. The callback's `head` buffer is empty.

For HTTPS or WSS with `serve`, pass [both TLS options](http-runtime.md#serve-over-https).
The CLI owns the certificate even if the application uses `node:https`.
With `run --node`, use `https.createServer({ cert, key }, handler)` with
PEM strings or buffers. Use an unencrypted key. Client certificate
authentication and HTTP/2 are unsupported.

All requests on a TCP connection share one virtual `req.socket`. The server
emits `connection` with the first request it dispatches on the connection.
The socket emits `close` once, when either side closes the connection.
Destroying it closes the connection. An application can keep idle sockets and
destroy them during shutdown. Listeners added to a socket stay on it for later
requests, as in Node.js. An upgrade gets a duplex socket of its own, with its
own `connection` event. In-process dispatch with `Server#handleFetch()` still
creates one socket for each request.
If the client disconnects or the transport deadline expires while a handler
is pending, the bridge destroys the unfinished response. Use
`res.once("close", ...)` to release request resources and check
`res.writableFinished` to distinguish a completed response from an interruption.

### Framework production builds

Build with the framework's regular Node toolchain. Run the generated server
from your app's root. Keep its assets and dependencies alongside it.

| Framework and build | Start the server |
| --- | --- |
| [Nuxt](../examples/nuxt/) with Nitro's Node preset | `offscript serve .output/server/index.mjs` |
| SvelteKit with adapter-node | `offscript serve build/index.js` |
| Astro with the standalone Node adapter | `offscript serve dist/server/entry.mjs` |
| Next.js with `output: "standalone"` | `offscript serve .next/standalone/server.js` |

Offscript looks for startup calls such as `listen()` in the entry or a
single local re-export. This check reads at most 1 MiB per file and never
executes a trial run. Use `--node` for larger bundles or a listener hidden
behind an import. Use `--fetch` to disable detection. Detected apps get read-only
project files and a limited environment. Explicit `--node` gives full host
file and environment access. Only serve [trusted applications](security.md).

For Next.js, serve `.next/static` and any `public` directory separately or
copy them to `.next/standalone/.next/static` and `.next/standalone/public`.
When measuring startup, time the first rendered page. Next.js can load
more modules after it starts listening.

These are experimental paths tested on small SSR and JSON routes. Check
your own plugins, data sources and client assets. Native addons and Unix
sockets remain unsupported.

Embedders and the browser playground retain in-process dispatch. Calling
`listen()` there never opens a host port.

## Packages and `node_modules`

Install dependencies with your existing package manager first. For example,
the [Hono quickstart](../README.md#use-npm-packages) uses
`npm install hono@4.13.24`. Offscript reads installed packages in
`node_modules/`. It doesn't download dependencies on first import.
The resolver supports `package.json` conditional `exports`, `imports`,
`main`, JSON files, ES modules and static CommonJS `require` calls.
With `--node` enabled, `node:*` and bare built-in names such as `fs`
resolve before package lookup. `offscript compile --node` bundles the
resolved graph into the executable. Other files the program reads at
runtime still need to be available.

HTTP programs (`offscript serve`, `offscript compile --runtime http`) resolve
use worker and browser export conditions without Node.js built-ins. An ES module entry
(`.ts`, `.mts`, `.cts`, `.js` or `.mjs`) can import npm packages
such as `hono` or `zod` straight from `node_modules/` with no bundler. When
the entry neither calls `serve()` nor adds a `fetch` listener, its default
export serves requests if it has a `fetch` method (`export default app`,
`export default { fetch(request) { ... } }`). HTTP handlers can use `for await...of` and async generators. Module
initialization must stay synchronous. Local TypeScript is checked
against the HTTP declarations, and imported packages are typed `any`.

A library host resolves modules itself through `Host::load_module`, which
refuses every specifier by default.

## Supported surface

**Globals (6):** `Buffer`, `process`, `setImmediate`, `clearImmediate`,
`global` (`=== globalThis`), and `WebSocket` (Node 22+ fallback).

Between callbacks in a batch of `setImmediate` calls, Offscript runs the
`process.nextTick` queue and promise jobs. A job can cancel a later
immediate. New immediates wait for the next batch.

Unhandled promise rejections are reported after the batch. If a callback
throws, the order of its remaining ticks and jobs can differ from Node.js.

### Built-in modules (48)

| Module | Bare alias | Highlights |
| --- | --- | --- |
| `node:assert` | `assert` | `ok`, `strictEqual`, `deepStrictEqual`, `throws`, `rejects`, `doesNotReject`, `match`, `AssertionError`, `strict` |
| `node:assert/strict` | `assert/strict` | Strict-mode default export |
| `node:async_hooks` | `async_hooks` | Native `AsyncLocalStorage` (`run`, `enterWith`, `exit`, `bind`, `snapshot`, `getStore`, `disable`), `AsyncResource` |
| `node:buffer` | `buffer` | `Buffer` (utf8/hex/base64/base64url/latin1/utf16le/ascii, int/float/BigInt), `Blob`, `File`, `atob`/`btoa`, `isUtf8`/`isAscii`, `transcode` |
| `node:child_process` | `child_process` | Deny-by-default stub (`spawn`/`exec`/`execFile`/`fork`/`*Sync` throw `EACCES`) so SDKs load cleanly |
| `node:console` | `console` | `Console` class (`stdout`/`stderr`, `group`/`count`/`time`/`dir`/`trace`/`assert`/`table`) |
| `node:constants` | `constants` | POSIX/OS/FS/crypto constants (`ENOENT`, `SIGTERM`, `O_RDONLY`, `RSA_PKCS1_OAEP_PADDING`, ...) |
| `node:crypto` | `crypto` | Pure-Rust hashes/HMAC (`md5`, `sha1`, `sha2/3`, `blake2`, `shake`), ciphers (`aes-*-cbc/ctr/ecb/gcm/wrap`, `chacha20*`), KDFs (`pbkdf2`, `scrypt`, `hkdf`, RFC 9106 `argon2*`), `random*`, `timingSafeEqual`, `KeyObject`, `generateKeyPair*`, `sign`/`verify`, RSA encrypt/decrypt, `diffieHellman`/`ECDH`, `webcrypto` |
| `node:diagnostics_channel` | `diagnostics_channel` | `channel`, `subscribe`, `unsubscribe`, `hasSubscribers`, `tracingChannel`, `TracingChannel` |
| `node:dns` | `dns` | `lookup` (literal IP fast-path + `Host::dns_lookup`; the system resolver on the CLI), `lookupService`, `resolve*`, `Resolver` |
| `node:dns/promises` | `dns/promises` | Promise-based `lookup`, `resolve*`, `Resolver` |
| `node:events` | `events` | `EventEmitter`, `once`, `on`, `getEventListeners`, `setMaxListeners`, `addAbortListener`, `EventEmitterAsyncResource` |
| `node:fs` | `fs` | FS over `Host::fs_*` (real files on the CLI): sync/callback file & dir ops, virtual fd table (`open`/`read`/`write`/`readv`/`writev`/`fstat`/`ftruncate`/`fsync`), `Dir`/`opendir`, `openAsBlob`, `ReadStream`/`WriteStream`, `Stats`, `Dirent`, `constants`, `promises` |
| `node:fs/promises` | `fs/promises` | Promise-based FS + `open()` returning `FileHandle` (`[Symbol.asyncDispose]`) |
| `node:http` | `http` | Client (`request`/`get`/`Agent`) over `fetch()`, `Server`/`ServerResponse` with `Server#handleFetch(Request)`, ES5-callable `IncomingMessage`/`OutgoingMessage`/`ServerResponse`, `WebSocket`, `METHODS`, `STATUS_CODES` |
| `node:http2` | `http2` | `constants`, settings helpers, `createServer`/`createSecureServer`, `Http2ServerRequest`/`Response`, `connect` (`ERR_HTTP2_UNSUPPORTED_PROTOCOL`) |
| `node:https` | `https` | HTTPS defaults (port 443), `Agent`, `request`, `get`, `createServer` |
| `node:inspector` | `inspector` | `url()` returns `undefined` and `close()` does nothing. Debug sessions, `open()` and `waitForDebugger()` throw `ERR_INSPECTOR_NOT_AVAILABLE`. |
| `node:module` | `module` | `builtinModules`, `isBuiltin`, `createRequire()` for built-ins and JSON, `Module`, `SourceMap`, `register`/`registerHooks`. With the default runtime, `offscript run --node` can also resolve synchronous JS packages and `.cjs` files using `createRequire(import.meta.url)`. Native addons and modules with top-level await are unsupported. |
| `node:net` | `net` | TCP `Socket` (`Duplex`) over `Host::start_tcp_connect`/`tcp_*`, `connect`/`createConnection`, `isIP*`, `BlockList`, `SocketAddress`, `Server` |
| `node:os` | `os` | POSIX metadata (`EOL`, `devNull`, `platform`, `arch`, `endianness`, `hostname`, `homedir`, `tmpdir`, `cpus`, `availableParallelism`, `constants`) |
| `node:path` | `path` | POSIX default + `.posix`/`.win32` (`join`, `resolve`, `relative`, `normalize`, `parse`, `format`, `dirname`, `basename`, `extname`, `isAbsolute`, `matchesGlob`) |
| `node:path/posix` | `path/posix` | POSIX path operations |
| `node:path/win32` | `path/win32` | Win32 path operations (drive letters, UNC, backslashes) |
| `node:perf_hooks` | `perf_hooks` | Global `performance` and `PerformanceObserver` share the module's timeline (`now`, `timeOrigin`, `mark`, `measure`, `getEntries*`, `timerify`, `eventLoopUtilization`). The module also exports `monitorEventLoopDelay`. |
| `node:process` | `process` | Lazy `env` proxy, `cwd`/`chdir`, `nextTick`, `hrtime`, `uptime`, `stdout`/`stderr`/`stdin`, `exit`/`exitCode`, `getBuiltinModule`, `loadEnvFile`, `EventEmitter` |
| `node:punycode` | `punycode` | RFC 3492 `encode`, `decode`, `toASCII`, `toUnicode`, `ucs2.{encode,decode}` |
| `node:querystring` | `querystring` | `parse`/`decode`, `stringify`/`encode`, `escape`, `unescape` |
| `node:readline` | `readline` | Streaming `Interface`, `createInterface`, async iteration, `question`, `Readline`, cursor helpers, `promises` |
| `node:readline/promises` | `readline/promises` | Promise-based `createInterface` / `question` |
| `node:sqlite` | `sqlite` | Diskless `DatabaseSync`, `StatementSync`, `SQLTagStore`, `backup`, `constants` (FTS5, JSON1, RTree, `serialize`/`deserialize`, defensive mode, CTE step guard) |
| `node:stream` | `stream` | Node v24 port: `Readable`, `Writable`, `Duplex`, `Transform`, `PassThrough`, `pipeline`, `finished`, `compose`, `duplexPair`, `from`/`fromWeb`/`toWeb` |
| `node:stream/consumers` | `stream/consumers` | `arrayBuffer`, `blob`, `buffer`, `json`, `text` |
| `node:stream/promises` | `stream/promises` | Promise-based `pipeline`, `finished` |
| `node:stream/web` | `stream/web` | Re-exports native WHATWG Web Streams, text transform streams, and compression streams |
| `node:string_decoder` | `string_decoder` | Stateful UTF-8 / UTF-16LE / Base64 / Latin1 `StringDecoder` |
| `node:timers` | `timers` | `setTimeout`/`setInterval`/`setImmediate` + `clear*` with `ref`/`unref`/`refresh`/`hasRef` |
| `node:timers/promises` | `timers/promises` | `setTimeout`, `setImmediate`, `setInterval` (async iter), `scheduler.{wait,yield}` + `AbortSignal` |
| `node:tls` | `tls` | `TLSSocket`, `connect` (direct TLS + in-place STARTTLS upgrade, e.g. PostgreSQL `SSLRequest`), `convertALPNProtocols`, `getCACertificates` |
| `node:tty` | `tty` | `isatty` (`false`), `ReadStream`, `WriteStream` |
| `node:url` | `url` | `URL`, `URLPattern`, `URLSearchParams`, `parse`/`format`/`resolve`, `fileURLToPath*`, `pathToFileURL`, `urlToHttpOptions`, `domainToASCII`/`Unicode` |
| `node:util` | `util` | `format*`, `inspect`, `promisify`/`callbackify`, `inherits`, `deprecate`, `debuglog`, `isDeepStrictEqual`, `parseArgs`, `parseEnv`, `MIMEType`, `styleText`, `getCallSites`, `aborted`, `types` |
| `node:util/types` | `util/types` | Engine-backed brand checks (`isPromise`, `isDate`, `isRegExp`, `isMap`, `isSet`, `isProxy`, `isTypedArray`, `isArrayBuffer`, `isAsyncFunction`, `isNativeError`, ...) |
| `node:v8` | `v8` | `startupSnapshot`, `getHeap*Statistics`, `cachedDataVersionTag`, `Serializer`/`Deserializer`, `serialize`/`deserialize` |
| `node:vm` | `vm` | `compileFunction(code, params, options)` runs in the current realm under the host’s dynamic function policy. Use trusted code and simple ASCII parameter names. `filename` is accepted but does not change stack traces. Contexts, other options and the `Script` API are unsupported. |
| `node:wasi` | `wasi` | WASI Preview 1 (46 syscalls) for guest modules over Offscript `WebAssembly`, `node:fs` jailed to `preopens` (`ENOTCAPABLE` on traversal), `node:crypto`, `process` |
| `node:worker_threads` | `worker_threads` | Main-thread metadata (`isMainThread: true`), `MessageChannel`/`MessagePort`/`BroadcastChannel`, `get/setEnvironmentData`; `Worker` throws `ERR_NOT_IMPLEMENTED` |
| `node:zlib` | `zlib` | `gzip`/`gunzip`/`deflate*`/`inflate*`/`unzip`/`brotli*`/`zstd*` (sync, callback, `Transform` streams, ES5 subclassing), `crc32`, `constants` |

## Embedding host integration

All hooks live on `offscript::embedding::Host` (with supporting types in
`offscript::embedding::*`) and are deny-by-default. To grant real I/O without
writing it yourself, delegate a hook to (or wrap) the implementation the CLI
uses:

| Built-in | Grants | Typical use |
| --- | --- | --- |
| `StdFs` / `StdFs::rooted(jail_dir)` | `fs_*` hooks over the host filesystem, optionally confined to one directory | Tools, build steps, a private directory for each sandbox |
| `StdDns` | `dns_lookup` through the system resolver | Database and API clients |
| `HttpFetch` | `start_fetch` over a real HTTP(S) client | Outbound `fetch` / `node:http` client |
| `StdEnv` | `env_vars`, `cwd`, `argv` from the process | CLI-like programs |

Wrap them to filter (paths, hosts, resolved IPs, environment keys) before
delegating; [`security.md`](security.md) lists what each one exposes. The
hooks themselves:

- **Env / CWD / Argv / Stdio:** `env_vars(&self) -> Vec<(String, String)>`,
  `cwd(&self) -> Option<String>`, `argv(&self) -> Vec<String>`,
  `write_stdio(&mut self, realm, fd, bytes) -> bool` (`false` falls back to
  console). The CLI grants the process's env, cwd and argv.
- **TCP & TLS (`node:net`/`node:tls`):** `start_tcp_connect(realm, id: TcpId, TcpConnectRequest) -> bool`,
  `start_tcp_upgrade_tls(realm, id, server_name) -> bool`,
  `tcp_write(realm, id, bytes) -> bool`, `tcp_end(realm, id)`,
  `tcp_destroy(realm, id)`. Deliver events between turns (then drain
  `func/fs_promise_drain`) via `deliver_tcp_connected`,
  `deliver_tcp_tls_upgraded`, `deliver_tcp_data`, `deliver_tcp_eof`,
  `deliver_tcp_error`, and `retire_tcp_sockets`.
- **DNS (`node:dns`):** `dns_lookup(realm, hostname, family) -> Result<Vec<DnsRecord>, (String, String)>`
  (literal IPs resolve in guest JS without calling the host).
- **FS (`node:fs`):** paths arrive canonicalized (absolute POSIX, no NUL
  or `..`). Hooks: `fs_read_file`, `fs_write_file`, `fs_mkdir`, `fs_readdir`,
  `fs_stat`, `fs_unlink`, `fs_rm`, `fs_rename`, `fs_realpath` (using `FsError`,
  `FsMetadata`, `FsDirEntry`).
- **Sandboxed SQLite (`node:sqlite`):** `:memory:` runs in bounded host RAM
  (64 MiB max). File databases default to `Host::fs_read_file`/`fs_write_file`
  (or `EACCES` if unimplemented); override `Host::sqlite_open(realm, path, read_only) -> Option<Result<Box<dyn SqliteStorage>, FsError>>`
  for page-level storage (`file_size`, `read_at`, `write_at`, `truncate`,
  `sync`, `close`). Journals/temp tables stay in RAM.

```rust
use offscript::embedding::{FsError, Host, RealmId, State};
use std::collections::HashMap;

struct App { state: State, files: HashMap<String, Vec<u8>> }
impl Host for App {
    fn offscript(&self) -> &State { &self.state }
    fn offscript_mut(&mut self) -> &mut State { &mut self.state }
    fn runtime_charge(&mut self, _bytes: usize) -> offscript::wasmtime::Result<()> { Ok(()) }
    fn env_vars(&self) -> Vec<(String, String)> { vec![("NODE_ENV".into(), "production".into())] }
    fn cwd(&self) -> Option<String> { Some("/app".into()) }
    fn fs_read_file(&mut self, _r: RealmId, path: &str) -> Result<Vec<u8>, FsError> {
        self.files.get(path).cloned().ok_or_else(|| FsError::enoent(path))
    }
    fn fs_write_file(&mut self, _r: RealmId, path: &str, data: &[u8], append: bool) -> Result<(), FsError> {
        let f = self.files.entry(path.to_owned()).or_default();
        if !append { f.clear(); }
        f.extend_from_slice(data);
        Ok(())
    }
}
```

> **Async event-loop hosts (e.g. Tokio):** when `enable_shared_memory` is active,
> call `offscript::embedding::set_shared_memory_can_block(&mut store, false)`.
> Otherwise long idle timers (e.g. `stripe`'s 80 s `req.setTimeout`) block
> `fs_atomics_poll` synchronously instead of returning so the host can service
> `start_fetch` / `start_tcp_connect`.

## Resource limits and tested packages

- **Resource bounds** (full threat model in [`security.md`](security.md)):
  64 MiB caps on crypto/zlib/IO/WASI/SQLite payloads and DBs; 1 MiB key caps &
  Argon2 limits (256 MiB / 1,024 passes / 64 lanes, zeroize-on-drop, proportional
  `runtime_charge`); zstd `windowLog <= 27`; SQLite defensive mode + no
  extensions/ATTACH + progress-handler CTE budget (64 DBs / 512 statements per
  Store); 1,024-handle caps on virtual FDs, WASI FDs, TCP sockets, and
  `createRequire` module cache per require function, bounded `perf_hooks` entries (~10,000),
  `child_process` (`EACCES`) and `worker_threads.Worker` (`ERR_NOT_IMPLEMENTED`)
  disabled.
- **Package compatibility.** The following packages have been exercised with
  Offscript. Test the APIs and package versions your application uses.
  - *Web & SSR:* React 19, Vue 3, Preact, Hono, Express, Koa, Fastify, H3, tRPC, `ws`
  - *Databases & Wasm-in-Wasm:* Drizzle (incl. `sqlite-proxy`), Kysely, Knex, `postgres`, `pg`, `mysql2`, `ioredis`, `hash-wasm`, `@resvg/resvg-wasm`
  - *Cloud, AI, Auth & Crypto:* Stripe, Axios, OpenAI, Anthropic, Vercel AI, Supabase, Resend, AWS SDK v3, Better Auth, `jose`, `jsonwebtoken`, `bcryptjs`, Zod, Valibot, Ajv, GraphQL, Effect, RxJS
  - *Docs, Media & Tooling:* `nodemailer`, `pdf-lib`, `exceljs`, `pngjs`, `qrcode`, `archiver`, PostCSS, Babel parser, Acorn, Terser, Cheerio, Marked, KaTeX, Handlebars, YAML/TOML/CSV/XML parsers, Winston, Pino, Commander, Lodash-es, Dayjs, Luxon, Date-fns
