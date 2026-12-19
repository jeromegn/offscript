# Node.js Compatibility (`--node`)

The experimental `--node` flag adds Node.js globals and built-ins to
JavaScript and TypeScript scripts. It works with `offscript run` and
`offscript compile` for the script runtime. For HTTP handlers, use
[Web APIs](web-platform.md) and [`offscript serve`](http-runtime.md).
See the [trust model](security.md) and [measurements](benchmarks.md).
`--node-compat` is accepted as an alias of `--node`.

## CLI and library access

| | CLI (`offscript run --node`, `offscript compile --node` executables) | Rust library (`offscript::embedding::Host`) |
| --- | --- | --- |
| `node_modules/` packages | Resolved natively in Rust (`package.json` `exports`/`imports`/`main`, ESM and static CJS) | `Host::load_module` (denied by default) |
| `node:fs` | Real host filesystem (`StdFs`) | `EACCES` until the embedder grants it |
| `node:dns` | Real resolver (`StdDns`) | `ENOTFOUND` until granted |
| `fetch` / `node:http` client | Real outbound HTTP (`HttpFetch`) | Rejected until granted |
| `process.env` / `cwd()` / `argv` | The process's own (`StdEnv`) | `[]` / `"/"` / `["node"]` |

Use the CLI for trusted programs. Library embedders can opt into, wrap or
replace the CLI's I/O hooks
(`offscript::embedding::{StdFs, StdDns, HttpFetch, StdEnv}`). For untrusted programs, also review [dynamic code, WebAssembly
and caching defaults](security.md#2-host-surface-offscriptembeddinghost).

## Design

- **Zero default overhead:** off by default (`JavascriptOptions::node_compat = false`,
  `units::option_bits` bit 50). When off, all `fs_node_*` natives, globals, and
  `offscript:node` imports are stripped (`+51 B` / `+0.005%` minimal Wasm,
  `0.0%` Zoo instruction delta).
- **I/O permissions.** The default `embedding::Host` hooks deny external I/O
  (empty env, `"/"` cwd, `ECONNREFUSED`
  TCP, `ENOTSUP` STARTTLS, `ENOTFOUND` DNS, `EACCES` FS). The CLI grants real
  I/O through the same hooks.
- **Pure-Rust host services & sandboxed SQLite:** `node:crypto` uses pinned
  RustCrypto crates (zero `ring`); `node:zlib` uses `flate2`/`brotli`/`zstd`;
  `node:sqlite` (bundled SQLite 3.54, default `node-sqlite` feature) runs over an
  in-process custom VFS whose file databases go through the host's `fs_*`
  hooks, never through SQLite's own OS layer.
- **Native engine integration:** `process.nextTick` drains ahead of microtasks
  via `fs_tick_poll`; `AsyncLocalStorage` binds to `fs_job_owner_{get,set}`;
  `util/types` checks internal brands via `fs_node_type_of`;
  `Error.captureStackTrace` supports `Error.prepareStackTrace`.
  When Web Crypto is included, `node:crypto`'s `randomUUID()` shares its
  internal UUID formatter and draws fresh bytes on every call. Replacing
  `globalThis.crypto.randomUUID` has no effect on the Node method. Builds
  without Web Crypto retain the JS formatter and optional entropy cache.
- **Dual specifier routing:** all 46 built-ins resolve under `node:<name>` and
  bare `<name>` before `Host::load_module`.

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
Complete `.d.ts` declarations for all globals and 46 modules (including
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
packages the same way, without the Node.js built-ins: an ES module entry
(`.ts`, `.mts`, `.cts`, `.js` or `.mjs`) can import npm packages
such as `hono` or `zod` straight from `node_modules/` with no bundler. When
the entry neither calls `serve()` nor adds a `fetch` listener, its default
export serves requests if it has a `fetch` method (`export default app`,
`export default { fetch(request) { ... } }`). HTTP modules cannot yet use
top-level await, `for await` or async generators; local TypeScript is checked
against the HTTP declarations, and imported packages are typed `any`.

A library host resolves modules itself through `Host::load_module`, which
refuses every specifier by default.

## Supported surface

**Globals (6):** `Buffer`, `process`, `setImmediate`, `clearImmediate`,
`global` (`=== globalThis`), and `WebSocket` (Node 22+ fallback).

### Built-in modules (46)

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
| `node:module` | `module` | `builtinModules`, `isBuiltin`, sync `createRequire()` (46 built-ins + `.json` through the host FS, bounded cache), `Module`, `SourceMap`, `register`/`registerHooks` |
| `node:net` | `net` | TCP `Socket` (`Duplex`) over `Host::start_tcp_connect`/`tcp_*`, `connect`/`createConnection`, `isIP*`, `BlockList`, `SocketAddress`, `Server` |
| `node:os` | `os` | POSIX metadata (`EOL`, `devNull`, `platform`, `arch`, `endianness`, `hostname`, `homedir`, `tmpdir`, `cpus`, `availableParallelism`, `constants`) |
| `node:path` | `path` | POSIX default + `.posix`/`.win32` (`join`, `resolve`, `relative`, `normalize`, `parse`, `format`, `dirname`, `basename`, `extname`, `isAbsolute`, `matchesGlob`) |
| `node:path/posix` | `path/posix` | POSIX path operations |
| `node:path/win32` | `path/win32` | Win32 path operations (drive letters, UNC, backslashes) |
| `node:perf_hooks` | `perf_hooks` | `performance` (`now`, `timeOrigin`, `mark`, `measure`, `getEntries*`, `timerify`, `eventLoopUtilization`), `PerformanceObserver`, `monitorEventLoopDelay` |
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
| `StdFs` / `StdFs::rooted(jail_dir)` | `fs_*` hooks over the host filesystem, optionally confined to one directory | Tools, build steps, a per-tenant data directory |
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

## Bounds, performance & verification

- **Resource bounds** (full threat model in [`security.md`](security.md)):
  64 MiB caps on crypto/zlib/IO/WASI/SQLite payloads and DBs; 1 MiB key caps &
  Argon2 limits (256 MiB / 1,024 passes / 64 lanes, zeroize-on-drop, proportional
  `runtime_charge`); zstd `windowLog <= 27`; SQLite defensive mode + no
  extensions/ATTACH + progress-handler CTE budget (64 DBs / 512 statements per
  Store); 1,024-handle caps on virtual FDs, WASI FDs, TCP sockets, and
  `createRequire` JSON cache; bounded `perf_hooks` entries (~10,000);
  `child_process` (`EACCES`) and `worker_threads.Worker` (`ERR_NOT_IMPLEMENTED`)
  disabled.
- **Default-path gate (`node_compat: false`, `scripts/perf-gate.py` 54/54 ok):**
  `+51 B` (`+0.005%`) minimal Wasm, `0.0%` Zoo instruction delta, `-0.6%`
  compile peak RSS.
- **Soak & throughput (`--node`, [`benchmarks.md`](benchmarks.md)):** on
  identical `node:*` code vs. Node.js 26, middleware + `AsyncLocalStorage` +
  HMAC + gzip hits **7.1k vs. 5.8k req/s** (**7.4 vs. 15.1 ms** p99, **78 vs.
  151 MiB** RSS). The 5,000-request concurrency soak (AES-256-GCM, HMAC,
  gzip/gunzip `pipeline`, `http.Server#handleFetch`, `AsyncLocalStorage`,
  `perf_hooks`) completes in 2.95 s with **35.1 vs. 45.2 ms** p99 and 99 MiB
  peak RSS (**+6.3 MiB** over the 500-req baseline vs. Node **+52.6 MiB**),
  0 ALS leaks, and 0 handle exhaustions.
- **Test & ecosystem coverage:** 92/92 Rust unit/integration tests, 27/27
  pure-Rust crypto tests (incl. RFC 9106 Argon2), 1,026/1,026 `js_regressions`,
  9,375/9,375 Test262 across 14 core suites, 34/46 modules at 100% static ESM
  export parity with Node v24.22.2, 8/8 Node v24.22.2 differential suites, and
  **169 unmodified npm packages** (30 direct unbundled ESM imports), including:
  - *Web & SSR:* React 19, Vue 3, Preact, Hono, Express, Koa, Fastify, H3, tRPC, `ws`
  - *Databases & Wasm-in-Wasm:* Drizzle (incl. `sqlite-proxy`), Kysely, Knex, `postgres`, `pg`, `mysql2`, `ioredis`, `hash-wasm`, `@resvg/resvg-wasm`
  - *Cloud, AI, Auth & Crypto:* Stripe, Axios, OpenAI, Anthropic, Vercel AI, Supabase, Resend, AWS SDK v3, Better Auth, `jose`, `jsonwebtoken`, `bcryptjs`, Zod, Valibot, Ajv, GraphQL, Effect, RxJS
  - *Docs, Media & Tooling:* `nodemailer`, `pdf-lib`, `exceljs`, `pngjs`, `qrcode`, `archiver`, PostCSS, Babel parser, Acorn, Terser, Cheerio, Marked, KaTeX, Handlebars, YAML/TOML/CSV/XML parsers, Winston, Pino, Commander, Lodash-es, Dayjs, Luxon, Date-fns
