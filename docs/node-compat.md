# Node.js Compatibility Layer (`--node-compat`)

Offscript includes an **opt-in** Node.js compatibility layer for `Variant::Script`
runtimes and whole-program JavaScript builds, enabling unmodified Node.js and
TypeScript server packages (Hono, Express, Koa, Fastify, Drizzle ORM, Kysely,
`postgres`, `pg`, `ioredis`, Stripe, Better Auth, Vercel AI SDK, OpenAI,
Anthropic, Supabase, Resend, AWS SDK v3, tRPC, GraphQL, `jose`, `nodemailer`,
etc.) to run inside sandboxed Wasmtime realms.

See also: [Web Platform APIs](web-platform.md) (the `fetch`, Streams, Web
Crypto and `URL` globals this layer builds on), [security](security.md) (capability lockdown and
resource controls) and [benchmarks](benchmarks.md).

## Quickstart

A small CLI that uses `node:fs`, `node:path`, `process.argv` and an in-process
`node:http` server answering a Web `Request` through `Server#handleFetch`:

```js
// cli.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import http from "node:http";
import { createHash } from "node:crypto";

const [name = "world"] = process.argv.slice(2);
const file = join(process.cwd(), "greeting.txt");
writeFileSync(file, `hello ${name}\n`);
const body = readFileSync(file, "utf8");
console.log(body.trim(), createHash("sha256").update(body).digest("hex").slice(0, 12));

// No socket: the server's 'request' listeners answer a Web Request.
const server = http.createServer((req, res) => {
  res.setHeader("content-type", "text/plain");
  res.end(`${req.method} ${req.url} for ${process.env.USER ?? "anonymous"}`);
});
const response = await server.handleFetch(new Request("http://local/status"));
console.log(response.status, await response.text());
```

```sh
# The CLI grants the process's environment and working directory.
offscript run --node-compat cli.mjs -- Ada

# Or ship it as one native executable; its arguments become process.argv.
offscript compile --standalone --node-compat cli.mjs -o ./cli
./cli Ada
```

A Rust embedder decides what the same program may see. This host grants two
environment variables and an in-memory file system; every other capability
keeps its deny-by-default hook:

```rust
use offscript::embedding::{self, FsError, Host, RealmId, State};
use std::collections::HashMap;

struct App {
    state: State,
    files: HashMap<String, Vec<u8>>,
}

impl Host for App {
    fn offscript(&self) -> &State { &self.state }
    fn offscript_mut(&mut self) -> &mut State { &mut self.state }
    fn runtime_charge(&mut self, _bytes: usize) -> wasmtime::Result<()> { Ok(()) }

    fn env_vars(&self) -> Vec<(String, String)> {
        vec![("USER".into(), "ada".into()), ("NODE_ENV".into(), "production".into())]
    }
    fn cwd(&self) -> Option<String> { Some("/app".into()) }
    fn argv(&self) -> Vec<String> { vec!["Ada".into()] }

    // Paths arrive canonicalized: absolute, POSIX, no NUL bytes or `..`.
    fn fs_read_file(&mut self, _realm: RealmId, path: &str) -> Result<Vec<u8>, FsError> {
        self.files.get(path).cloned().ok_or_else(|| FsError::enoent(path))
    }
    fn fs_write_file(&mut self, _realm: RealmId, path: &str, data: &[u8], append: bool) -> Result<(), FsError> {
        let file = self.files.entry(path.to_owned()).or_default();
        if !append { file.clear(); }
        file.extend_from_slice(data);
        Ok(())
    }
}
```

Compile the program with `JavascriptOptions { node_compat: true, ..Default::default() }`
and link it with `embedding::link` on a `wasmtime::Linker<App>`.

## Design Principles

1. **Opt-in with zero default overhead.** Disabled by default
   (`JavascriptOptions::node_compat = false`, bit 50 in `units::option_bits`).
   When disabled, `node_compat::configure` strips every `fs_node_` native,
   global, and `offscript:node` Wasm import, leaving `fs_tick_poll` as a
   constant-zero stub. `scripts/perf-gate.py` against `origin/main` measures
   **+51 bytes (+0.005%)** on the minimal program, **0.0%** instruction delta
   across all 6 Zoo workloads, and **-0.5%** compile peak RSS.
2. **100% backwards-compatible `embedding::Host` trait.** Every new host hook is
   defaulted and **deny-by-default** (empty env, `"/"` cwd, stdio fallback,
   `ECONNREFUSED` on TCP, `ENOTSUP` on STARTTLS, `ENOTFOUND` on DNS, `EACCES` on
   FS). Existing hosts compile and behave identically with zero changes.
3. **Pure-Rust crypto, compression, and sandboxed SQLite (zero `ring`).**
   `node:crypto` runs over pinned RustCrypto crates in
   `crates/crypto-host/node_crypto.rs` (`sha2`, `sha1`, `md-5`, `blake2`,
   `hmac`, `pbkdf2`, `scrypt`, `hkdf`, pure-Rust RFC 9106 `argon2d`/`argon2i`/
   `argon2id`, `aes`, `aes-gcm`, `cbc`, `ctr`, `chacha20`, `chacha20poly1305`,
   `rsa`, `p256`, `p384`, `p521`, `ed25519-dalek`, `x25519-dalek`, `getrandom`).
   `node:zlib` runs over `flate2`, `brotli`, and `zstd`. `node:sqlite` runs
   bundled SQLite 3.54 (`libsqlite3-sys`, behind the default `node-sqlite`
   feature) exclusively over an in-process custom VFS that never touches host
   OS disks.
4. **Native engine integration.**
   - `process.nextTick` drains through the runtime's `fs_tick_poll` hook ahead
     of Promise microtasks and timers.
   - `AsyncLocalStorage` binds directly to the runtime's job-owner hooks
     (`fs_job_owner_get` / `fs_job_owner_set`), so context survives Promises,
     `async`/`await`, timers, `nextTick`, `fetch()`, `node:http`, and virtual
     TCP/TLS callbacks.
   - `util/types` reads internal object brands directly via `fs_node_type_of`
     (Proxy- and forgery-resistant).
   - `Error.captureStackTrace` supports V8 `Error.prepareStackTrace(err, callSites)`.
5. **Dual specifier routing.** Built-ins resolve under both `node:<name>` and
   bare `<name>` before `Host::load_module` is consulted. Non-built-ins
   (relative imports, `blobtree:*`, unknown `node:*` modules such as
   `node:inspector`) continue to route to `Host::load_module`.

## Enabling the Layer

### CLI

```sh
offscript run --node-compat app.mjs
offscript compile --node-compat app.mjs -o app.wasm
offscript compile --link runtime --node-compat app.mjs -o app.wasm

# TypeScript end-to-end (type-checked by TS7 against NODE_COMPAT_DTS):
offscript run --mode js --node-compat app.ts
offscript compile --mode js --node-compat app.ts -o app.wasm
offscript compile --mode js --link runtime --node-compat app.ts -o app.wasm
```

### Rust Embedder

```rust
let mut options = offscript::JavascriptOptions::default();
options.node_compat = true;
```

### TypeScript Declarations

Complete `.d.ts` declarations for all Node/Web globals and all 46 built-in
modules (both `node:<name>` and bare `<name>`, including strongly typed
`Server#handleFetch`) are exported as:

- `offscript::NODE_COMPAT_DTS` (`&'static str`)
- `offscript::node_compat_dts()`
- `offscript::target::NODE_COMPAT_DECLARATIONS`

Verified with **0 diagnostics** under `tsrs` both standalone with `src/script.d.ts`
and alongside `src/http/host.d.ts`. Automatically loaded (together with standard
[Web Platform globals](web-platform.md) when not compiling with `--runtime http`) by `offscript run` /
`offscript compile` when `--mode js --node-compat` is passed for `.ts` scripts
and multi-file `.ts` module graphs (`modules::bundle_native_with_options` /
`modules::bundle_file_with_options`).

## Supported Surface

### Globals (6)

`Buffer`, `process`, `setImmediate`, `clearImmediate`, `global` (`=== globalThis`),
and `WebSocket` (Node 22+ fallback when no host `WebSocket` is defined).

### Built-in Modules (46)

| Module | Bare Alias | Highlights |
| --- | --- | --- |
| `node:assert` | `assert` | `ok`, `strictEqual`, `deepStrictEqual`, `rejects`, `doesNotReject`, `throws`, `match`, `AssertionError`, `strict` |
| `node:assert/strict` | `assert/strict` | Strict-mode default export |
| `node:async_hooks` | `async_hooks` | Native `AsyncLocalStorage` (`run`, `enterWith`, `exit`, `bind`, `snapshot`, `getStore`, `disable`), `AsyncResource` |
| `node:buffer` | `buffer` | `Buffer` (`utf8`/`hex`/`base64`/`base64url`/`latin1`/`utf16le`/`ascii`, int/float/BigInt read/write), `Blob`, `File`, `atob`/`btoa`, `isUtf8`, `isAscii`, `transcode`, `kMaxLength` |
| `node:child_process` | `child_process` | Sandbox deny-by-default surface (`spawn`, `exec`, `execFile`, `fork`, `*Sync`, `ChildProcess` throw `EACCES`) so SDKs that statically import it load cleanly |
| `node:console` | `console` | `Console` class (`stdout`/`stderr` streams, `group`/`count`/`time`/`dir`/`trace`/`assert`/`table`) + module methods |
| `node:constants` | `constants` | Default and named POSIX/OS/FS/crypto constants (`ENOENT`, `SIGTERM`, `O_RDONLY`, `RSA_PKCS1_OAEP_PADDING`, etc.) |
| `node:crypto` | `crypto` | Pure-Rust hashes/HMAC (`md5`, `sha1`, `sha224..512`, `sha3-*`, `blake2b512`/`blake2s256`, `shake*`), ciphers (`aes-*-cbc/ctr/ecb/gcm`, `aes128/192/256-wrap` RFC 3394, `chacha20`, `chacha20-poly1305`), KDFs (`pbkdf2`, `scrypt`, `hkdf`, pure-Rust RFC 9106 `argon2`/`argon2Sync` for `argon2d`/`argon2i`/`argon2id`), `randomBytes`/`randomFill`/`randomUUID`/`randomUUIDv7`/`randomInt`/`timingSafeEqual`, `KeyObject`/`KeyObject.from(CryptoKey)`, `generateKeyPair(Sync)` (RSA/RSA-PSS/EC P-256/P-384/P-521/Ed25519/X25519, with `util.promisify.custom`), `sign`/`verify`, `publicEncrypt`/`privateDecrypt`/`privateEncrypt`/`publicDecrypt` (RSA-OAEP/PKCS1/NO_PADDING), `diffieHellman`, `createECDH`/`ECDH`/`ECDH.convertKey`, `getCipherInfo`, `webcrypto`/`subtle` |
| `node:diagnostics_channel` | `diagnostics_channel` | `channel`, `subscribe`, `unsubscribe`, `hasSubscribers`, `tracingChannel`, `TracingChannel` |
| `node:dns` | `dns` | `lookup` (literal IP fast-path + `Host::dns_lookup`, `util.promisify.custom`), `lookupService`, `resolve*`, `Resolver` |
| `node:dns/promises` | `dns/promises` | Promise-based `lookup`, `resolve*`, `Resolver` |
| `node:events` | `events` | Full `EventEmitter`, `once`, `on`, `getEventListeners`, `setMaxListeners`, `addAbortListener`, `EventEmitterAsyncResource` |
| `node:fs` | `fs` | Virtual FS over `Host::fs_*`: `readFile`/`writeFile`/`appendFile`/`mkdir`/`readdir`/`stat`/`lstat`/`statfs`/`exists`/`access`/`unlink`/`rm`/`rmdir`/`rename`/`copyFile`/`realpath`/`mkdtemp`/`mkdtempDisposableSync`/`truncate`/`cp` (sync + callback), virtual fd table (`open`/`close`/`fstat`/`read`/`write`/`readv`/`writev`/`ftruncate`/`fsync`/`fdatasync`), `Dir`/`opendir(Sync)`, `openAsBlob`, `ReadStream`/`WriteStream` (`FileReadStream`/`FileWriteStream`) with real virtual `.fd`, `Stats`, `Dirent`, `constants`, `promises` |
| `node:fs/promises` | `fs/promises` | Promise-based virtual FS (`opendir`, `statfs`, `mkdtempDisposable`, etc.) + `open()` returning `FileHandle` (`stat`, `read`, `write`, `readFile`, `writeFile`, `truncate`, `sync`, `datasync`, `close`, `[Symbol.asyncDispose]`) |
| `node:http` | `http` | Client (`request`/`get`/`ClientRequest`/`IncomingMessage`/`Agent`) over `fetch()`, `Server`/`ServerResponse` with `Server#handleFetch(Request)` (populates `host` and `transfer-encoding: chunked` for Express/Koa/body-parser), ES5-callable `IncomingMessage`/`OutgoingMessage`/`ServerResponse` (unblocking Fastify/`light-my-request`), `WebSocket`/`CloseEvent`/`MessageEvent`, `METHODS`, `STATUS_CODES`, `validateHeaderName`/`Value` |
| `node:http2` | `http2` | Full `constants`, `getDefaultSettings`/`getPackedSettings`/`getUnpackedSettings`, `createServer`/`createSecureServer`, `Http2ServerRequest`/`Http2ServerResponse`, `connect` (emits `ERR_HTTP2_UNSUPPORTED_PROTOCOL`) |
| `node:https` | `https` | HTTPS defaults (`port: 443`, `protocol: 'https:'`), `Agent`, `request`, `get`, `createServer` |
| `node:module` | `module` | `builtinModules`, `isBuiltin`, synchronous `createRequire()` for all 46 built-ins plus relative/absolute `.json` files via virtual `node:fs` (bounded `require.cache`; throws `ERR_UNKNOWN_BUILTIN_MODULE` for unknown `node:*`, `MODULE_NOT_FOUND` otherwise), `Module`, `constants`, `SourceMap`, `getSourceMapsSupport`/`setSourceMapsSupport`, `register`/`registerHooks` |
| `node:net` | `net` | Virtual TCP `Socket` (`Duplex` subclass) over `Host::start_tcp_connect`/`tcp_write`/`tcp_end`/`tcp_destroy`, `connect`/`createConnection`, `isIP`/`isIPv4`/`isIPv6`, `BlockList`, `SocketAddress`, `Server` |
| `node:os` | `os` | Sandboxed POSIX metadata (`EOL`, `devNull`, `platform`, `arch`, `endianness`, `hostname`, `homedir`, `tmpdir`, `cpus`, `availableParallelism`, `constants.{errno,signals,priority}`) |
| `node:path` | `path` | POSIX default + `.posix` & `.win32` (`join`, `resolve`, `relative`, `normalize`, `parse`, `format`, `dirname`, `basename`, `extname`, `isAbsolute`, `matchesGlob`) |
| `node:path/posix` | `path/posix` | POSIX path operations |
| `node:path/win32` | `path/win32` | Win32 path operations (drive letters, UNC paths, backslashes) |
| `node:perf_hooks` | `perf_hooks` | `performance` (`now`, `timeOrigin`, `mark`, `measure`, `clearMarks`, `clearMeasures`, `getEntries*`, `timerify`, `eventLoopUtilization`), top-level `timerify`/`eventLoopUtilization`, `PerformanceObserver`, `PerformanceEntry`/`Mark`/`Measure`, `monitorEventLoopDelay`, `constants` |
| `node:process` | `process` | `env` (lazy host proxy), `cwd`/`chdir`, `nextTick`, `hrtime`/`hrtime.bigint`, `uptime`, `stdout`/`stderr`/`stdin`, `emitWarning`, `exit`/`exitCode`, `getBuiltinModule` (lazy single-module sync loader), `loadEnvFile`, `getuid`/`geteuid`/`getgid`/`getegid`/`getgroups`, `setUncaughtExceptionCaptureCallback`/`hasUncaughtExceptionCaptureCallback`, `EventEmitter` methods |
| `node:punycode` | `punycode` | RFC 3492 `encode`, `decode`, `toASCII`, `toUnicode`, `ucs2.{encode,decode}` |
| `node:querystring` | `querystring` | `parse`/`decode`, `stringify`/`encode`, `escape`, `unescape` |
| `node:readline` | `readline` | Streaming line-by-line `Interface`, `createInterface`, `for await (const line of rl)`, `question`, `Readline`, cursor helpers, `promises` |
| `node:readline/promises` | `readline/promises` | Promise-based `createInterface` / `Interface#question` |
| `node:sqlite` | `sqlite` | Sandboxed `DatabaseSync`, `StatementSync`, `SQLTagStore` (`createTagStore`), `backup`, `constants` (FTS5, JSON1, RTree, column metadata, `serialize`/`deserialize`, BigInt/BLOB/array modes, defensive mode, progress-budget CTE guard; NEVER touches host OS disks — piggybacks on `Host::fs_*` by default or binds page-level `Host::sqlite_open` -> `Box<dyn SqliteStorage>`) |
| `node:stream` | `stream` | Full Node v24 stream port: `Readable`, `Writable`, `Duplex`, `Transform`, `PassThrough`, `Stream`, `pipeline`, `finished`, `addAbortSignal`, `compose`, `duplexPair`, `Readable.{from,fromWeb,toWeb,wrap}`, `Writable.{fromWeb,toWeb}`, `Duplex.{from,fromWeb,toWeb}` |
| `node:stream/consumers` | `stream/consumers` | `arrayBuffer`, `blob`, `buffer`, `json`, `text` |
| `node:stream/promises` | `stream/promises` | Promise-based `pipeline` and `finished` |
| `node:stream/web` | `stream/web` | Re-exports native WHATWG Web Streams (`ReadableStream`, `WritableStream`, `TransformStream`, `*QueueingStrategy`, `TextEncoderStream`, `TextDecoderStream`, `CompressionStream`, `DecompressionStream`) |
| `node:string_decoder` | `string_decoder` | Stateful UTF-8/UTF-16LE/Base64/Latin1 `StringDecoder` |
| `node:timers` | `timers` | `setTimeout`, `clearTimeout`, `setInterval`, `clearInterval`, `setImmediate`, `clearImmediate` with `ref()`/`unref()`/`refresh()`/`hasRef()` |
| `node:timers/promises` | `timers/promises` | `setTimeout`, `setImmediate`, `setInterval` (async iterator), `scheduler.{wait,yield}` with `AbortSignal` |
| `node:tls` | `tls` | `TLSSocket`, `connect` supporting both direct TLS (`tls.connect({ host, port, servername })`) and in-place STARTTLS upgrade (`tls.connect({ socket, servername })`, e.g. PostgreSQL `SSLRequest`) with symmetric parent/TLS socket teardown, `convertALPNProtocols`, `getCACertificates` |
| `node:tty` | `tty` | `isatty` (`false` in sandbox), `ReadStream`, `WriteStream` |
| `node:url` | `url` | `URL`, `URLPattern`, `URLSearchParams`, `parse`, `format`, `resolve`, `fileURLToPath`, `fileURLToPathBuffer`, `pathToFileURL`, `urlToHttpOptions`, `domainToASCII`, `domainToUnicode` |
| `node:util` | `util` | `format`, `formatWithOptions`, `inspect` (with `inspect.custom`), `promisify` (with `promisify.custom`), `callbackify`, `inherits`, `deprecate`, `debuglog`, `isDeepStrictEqual`, `parseArgs`, `parseEnv`, `MIMEType`, `MIMEParams`, `stripVTControlCharacters`, `styleText`, `getCallSites`, `convertProcessSignalToExitCode`, `transferableAbortController`/`Signal`, `aborted`, `TextEncoder`/`TextDecoder`, `getSystemErrorName`/`Map`/`Message`, `types` |
| `node:util/types` | `util/types` | Engine-backed brand checks (`isPromise`, `isDate`, `isRegExp`, `isMap`, `isSet`, `isProxy`, `isModuleNamespaceObject`, `isTypedArray`, `isArrayBuffer`, `isAsyncFunction`, `isGeneratorFunction`, `isBoxedPrimitive`, `isNativeError`, etc.) |
| `node:v8` | `v8` | `startupSnapshot`, `getHeapStatistics`/`Space`/`CodeStatistics`, `cachedDataVersionTag`, `Serializer`/`Deserializer`/`DefaultSerializer`/`DefaultDeserializer`, `serialize`/`deserialize` |
| `node:wasi` | `wasi` | Sandboxed WASI Preview 1 (`WASI`, `wasi_snapshot_preview1` 46 syscalls) over Offscript's `WebAssembly`, virtual `node:fs` strictly jailed to `preopens` (`ENOTCAPABLE` on traversal), `node:crypto`, and `process` |
| `node:worker_threads` | `worker_threads` | `isMainThread` (`true`), `threadId` (`0`), `parentPort` (`null`), `workerData` (`null`), `SHARE_ENV`, `MessageChannel`, `MessagePort`, `BroadcastChannel`, `getEnvironmentData`/`setEnvironmentData`, `markAsUntransferable`/`isMarkedAsUntransferable`/`markAsUncloneable`, `Worker` (throws `ERR_NOT_IMPLEMENTED`) |
| `node:zlib` | `zlib` | `gzip`/`gunzip`/`deflate`/`inflate`/`deflateRaw`/`inflateRaw`/`unzip`/`brotliCompress`/`brotliDecompress`/`zstdCompress`/`zstdDecompress` (sync + callback + `Transform` streams + ES5 subclassing & lazy `_handle.writeSync` compatibility for `pngjs`/`qrcode`), `crc32`, `constants` (including all `ZSTD_*`) |

## Embedding Host Integration (`embedding::Host`)

All hooks are defaulted on `offscript::embedding::Host` and re-exported under
`offscript::embedding::*`.

### Environment, CWD, Arguments, and Stdio

```rust
fn env_vars(&self) -> Vec<(String, String)> { Vec::new() }
fn cwd(&self) -> Option<String> { None }
fn argv(&self) -> Vec<String> { Vec::new() }
fn write_stdio(&mut self, _realm: RealmId, _fd: u32, _bytes: &[u8]) -> bool { false }
```

- `env_vars` backs `process.env` (a lazy proxy; empty by default).
- `cwd` backs `process.cwd()`; `None` lets the guest use `/`.
- `argv` supplies the script arguments that follow `process.argv[0]` and
  `process.argv[1]` (empty by default). The CLI forwards everything after `--`
  (`offscript run --node-compat app.mjs -- arg1 arg2`), and a standalone
  executable forwards its own arguments
  (`offscript compile --standalone --node-compat app.mjs -o app && ./app arg1 arg2`).
- `write_stdio` receives `process.stdout` / `process.stderr` bytes (fd 1 / 2);
  returning `false` falls back to the runtime's console output.

`offscript run` grants the process's environment and working directory.

### Virtual TCP & TLS (`node:net` / `node:tls`)

```rust
fn start_tcp_connect(&mut self, _realm: RealmId, _id: TcpId, _request: TcpConnectRequest) -> bool { false }
fn start_tcp_upgrade_tls(&mut self, _realm: RealmId, _id: TcpId, _server_name: &str) -> bool { false }
fn tcp_write(&mut self, _realm: RealmId, _id: TcpId, _bytes: &[u8]) -> bool { false }
fn tcp_end(&mut self, _realm: RealmId, _id: TcpId) {}
fn tcp_destroy(&mut self, _realm: RealmId, _id: TcpId) {}
```

Between turns, the host delivers socket events using the public functions in
`offscript::embedding` (followed by draining `func/fs_promise_drain`):

```rust
pub fn deliver_tcp_connected<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
    local: Option<(&str, u16)>,
    remote: Option<(&str, u16)>,
) -> wasmtime::Result<bool>;

pub fn deliver_tcp_tls_upgraded<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
    alpn: Option<&str>,
) -> wasmtime::Result<bool>;

pub fn deliver_tcp_data<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
    data: &[u8],
) -> wasmtime::Result<bool>;

pub fn deliver_tcp_eof<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
) -> wasmtime::Result<bool>;

pub fn deliver_tcp_error<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: TcpId,
    code: &str,
    message: &str,
) -> wasmtime::Result<bool>;

pub fn retire_tcp_sockets<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    realm: RealmId,
) -> wasmtime::Result<usize>;
```

Supporting types: `TcpId` (`id.raw() -> u64`), `TcpConnectRequest { host: String, port: u16, tls_server_name: Option<String> }`.

### Virtual DNS (`node:dns` / `node:dns/promises`)

```rust
fn dns_lookup(
    &mut self,
    _realm: RealmId,
    _hostname: &str,
    _family: u8,
) -> Result<Vec<DnsRecord>, (String, String)>
```

`DnsRecord { address: String, family: u8 }`. Literal IPv4/IPv6 addresses resolve
in guest JS without calling the host.

### Virtual Filesystem (`node:fs` / `node:fs/promises`)

Every path is canonicalized as an absolute POSIX path without NUL bytes or `..`
traversal before the host is invoked:

```rust
fn fs_read_file(&mut self, _realm: RealmId, _path: &str) -> Result<Vec<u8>, FsError>
fn fs_write_file(&mut self, _realm: RealmId, _path: &str, _data: &[u8], _append: bool) -> Result<(), FsError>
fn fs_mkdir(&mut self, _realm: RealmId, _path: &str, _recursive: bool) -> Result<(), FsError>
fn fs_readdir(&mut self, _realm: RealmId, _path: &str) -> Result<Vec<FsDirEntry>, FsError>
fn fs_stat(&mut self, _realm: RealmId, _path: &str, _follow_symlinks: bool) -> Result<FsMetadata, FsError>
fn fs_unlink(&mut self, _realm: RealmId, _path: &str) -> Result<(), FsError>
fn fs_rm(&mut self, _realm: RealmId, _path: &str, _recursive: bool, _force: bool) -> Result<(), FsError>
fn fs_rename(&mut self, _realm: RealmId, _from: &str, _to: &str) -> Result<(), FsError>
fn fs_realpath(&mut self, _realm: RealmId, _path: &str) -> Result<String, FsError>
```

Supporting types: `FsError`, `FsMetadata`, `FsDirEntry`.

### Sandboxed SQLite Storage (`node:sqlite`)

SQLite NEVER accesses the host OS filesystem. `:memory:` databases run in
bounded host RAM (`64 MiB` ceiling), and file-backed databases use one of two
sandboxed embedder paths:

1. **Zero-setup fallback (default):** When `Host::sqlite_open` returns `None`,
   Offscript automatically piggybacks on `Host::fs_read_file` and
   `Host::fs_write_file` (flushing committed snapshots on transaction commit and
   `close()`). Hosts that do not implement virtual FS automatically deny file
   databases with `EACCES`.
2. **Page/byte-range storage hook (for object-storage + local page-cache embedders):**
   Override `Host::sqlite_open` to return a `Box<dyn SqliteStorage>` bound
   directly to SQLite's custom `"offscript"` VFS (`xRead`/`xWrite`/`xTruncate`/
   `xSync`/`xFileSize`/`xClose`). Rollback journals and temp tables remain in
   bounded host RAM and are never routed to `SqliteStorage`.

```rust
pub trait SqliteStorage: Send {
    fn file_size(&mut self) -> Result<u64, FsError>;
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, FsError>;
    fn write_at(&mut self, offset: u64, data: &[u8]) -> Result<(), FsError>;
    fn truncate(&mut self, size: u64) -> Result<(), FsError>;
    fn sync(&mut self) -> Result<(), FsError>;
    fn close(&mut self) -> Result<(), FsError> { self.sync() }
}

// On embedding::Host:
fn sqlite_open(
    &mut self,
    _realm: RealmId,
    _path: &str,
    _read_only: bool,
) -> Option<Result<Box<dyn SqliteStorage>, FsError>> {
    None
}
```

### Critical Note for Async Event-Loop Hosts (e.g. Tokio)

If your embedder drives `fetch()` or virtual TCP sockets on an async host loop
and also enables shared memory (`enable_shared_memory`), call:

```rust
offscript::embedding::set_shared_memory_can_block(&mut store, false);
```

When `can_block` is `true`, `fs_atomics_poll` synchronously sleeps for future
guest timers before returning from `import_module` / `fs_promise_drain`. Packages
like `stripe` install long idle request timers (e.g. `req.setTimeout(80_000)` on
`node:https`), which would block the host thread from servicing `Host::start_fetch`
or `Host::start_tcp_connect`. Setting `can_block = false` ensures
`fs_promise_drain` fires already-due timers and returns immediately when only
future timers remain.

## Security, Bounds, and Retention

- **Bounded host allocations & handles:**
  - `crypto_host.rs`: 1 MiB cap on secret keys (`OP_KEY_SECRET`) and encoded key
    documents (`OP_KEY_PUBLIC`/`OP_KEY_PRIVATE`/`OP_DIFFIE_HELLMAN`);
    `MAX_OUTPUT_BYTES` (64 MiB) cap on cipher/KDF/random outputs; Argon2 caps
    (`256 MiB` memory, `1,024` passes, `64` parallelism) with zeroize-on-drop;
    proportional `Host::runtime_charge` work charging before PBKDF2, scrypt,
    Argon2, and keypair generation; checked linear-memory slice arithmetic.
  - `zlib_host.rs`: bounded output caps for gzip/deflate/brotli/zstd (preventing
    zip-bomb OOMs), zstd windowLog cap (`<= 27`), checked linear-memory bounds,
    handle caps.
  - `sqlite_host.rs`: custom `"offscript"` VFS with zero host OS disk access,
    `SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION = 0`, `SQLITE_DBCONFIG_TRUSTED_SCHEMA = 0`,
    `SQLITE_DBCONFIG_DEFENSIVE = 1`, `SQLITE_LIMIT_ATTACHED = 0`, `64 MiB` max DB
    & result size, `64` open DBs / `512` prepared statements per Store, and
    `sqlite3_progress_handler` VM-step budget interrupting runaway recursive CTEs.
  - `mod_wasi.js`: `MAX_WASI_FDS = 1024`, `MAX_WASI_FILE_BYTES = 64 MiB`, strict
    preopen path-jail resolution (`ENOTCAPABLE` on any `..` escape or absolute path).
  - `io_host.rs`: `MAX_TCP_SOCKETS = 1024`, `MAX_PATH_BYTES = 4096`,
    `MAX_IO_BYTES = 64 MiB` (returns clean `EFBIG` instead of trapping),
    64 KiB chunked TCP delivery (`MAX_DELIVER_CHUNK`), guest callback throw
    triggers `Host::tcp_destroy` and drops the socket root, `retire_tcp_sockets`
    unconditionally removes every realm socket and invokes `Host::tcp_destroy`
    even if guest teardown traps mid-loop.
  - `mod_fs.js`: `MAX_OPEN_FDS = 1024` virtual file descriptors (`EMFILE`),
    `MAX_TRUNCATE_BYTES = 64 MiB` (`EFBIG`) checked before allocation.
  - `mod_net.js`: `_destroy` clears `_asyncFrame`, TLS callbacks, and abort
    signal listeners so closed sockets never retain AsyncLocalStorage stores.
  - `mod_perf_hooks.js`: amortized batch trimming at 10,000 entries and bounded
    per-observer queues.
  - `mod_module.js`: `createRequire` `.json` cache capped at 1,024 entries per
    require instance and gated through sandboxed `Host::fs_read_file`.
- See [`security.md`](security.md) for the overall host surface, capability
  lockdown and DoS/resource controls.
- **Sandboxed defaults:** `child_process.*` throws `EACCES`, `worker_threads.Worker`
  throws `ERR_NOT_IMPLEMENTED`, `net`/`tls`/`dns`/`fs` deny by default unless
  explicitly backed by the embedder's `Host` implementation.

## Performance & Verification

### Default Path (`node_compat: false`)

Measured with `scripts/perf-gate.py` (54/54 `ok`) when the layer landed, against
the `main` revision it was based on:

| Metric | Base (`a74fb3b43`) | With the layer | Delta |
| --- | ---: | ---: | ---: |
| `minimal.wasm_bytes` | 1,092,254 B | 1,092,305 B | +51 B (+0.005%) |
| `minimal.compile_instructions` | 3,558,741,868 | 3,556,065,895 | -0.1% |
| `minimal.compile_peak_rss_kib` | 123,160 KiB | 122,384 KiB | -0.6% |
| `string-append.scaling` | 4.00 | 3.99 | -0.2% |
| Zoo instructions (6 workloads) | baseline | +0.0% across all 6 | 0.0% |
| Zoo scores (6 workloads) | baseline | -0.4% to +0.5% | pass |
| Zoo run peak RSS (6 workloads) | baseline | -0.4% to -4.4% | pass |
| Zoo `wasm_bytes` (6 workloads) | baseline | +80 B each (+0.005%) | pass |

### `--node-compat` Runtime & Concurrency Soak Measurements

On a combined crypto/zlib/ALS benchmark (200x 1 KB SHA-256, 10x 1 MB SHA-256, 1 MB AES-256-GCM roundtrip, 100x 1 KB gzip, 1 MB gzip + brotli roundtrips, 50 concurrent `AsyncLocalStorage` + `pipeline(gzip -> gunzip)` streams):

- AOT `compile --node-compat`: 1.30 s, 272.0 MiB compile peak RSS, 4,972 KiB `.wasm`
- Warm-cached AOT `run`: **71 ms** total wall time, **74.4 MiB** peak RSS
- Pure-Rust throughput: 1 MB SHA-256 x10 in 4.6 ms (~2.2 GB/s), 1 MB AES-256-GCM
  roundtrip in 15.3 ms, 1 MB gzip roundtrip in 2.5 ms, 1 MB brotli roundtrip in
  3.4 ms, 50 concurrent ALS stream pipelines in 22.5 ms.

On a **5,000-request concurrency & memory-retention soak** (100 batches x 50 concurrent requests; each request runs AES-256-GCM encrypt/decrypt, HMAC-SHA256, streaming `pipeline(Readable -> Gzip -> Gunzip -> Writable)`, `http.Server#handleFetch`, `AsyncLocalStorage` isolation checks, and `performance.mark`/`measure`):

- **500 requests (10 batches):** 250 ms warm wall time, **76.9 MiB** peak RSS (`78,788 KiB`), 21.7–27.8 ms/batch
- **5,000 requests (100 batches — 10x load):** 2.55 s warm wall time (~0.51 ms/req), **77.5 MiB** peak RSS (`79,372 KiB`, **+0.6 MiB** total over 4,500 extra requests), flat latency (first 5 batches: 21.6–28.6 ms; middle 5: 24.3–26.3 ms; last 5: 25.3–28.5 ms), `perfEntries` bounded at ~10,000, **0 AsyncLocalStorage leaks** across 5,000 interleaved requests, and **0 handle table exhaustions** across 15,000 crypto + 10,000 zlib + 5,000 HTTP handles.

### Test & Ecosystem Coverage

- **92/92** Rust unit & integration tests (`node_compat`, `zlib_host`, `modules`, `module_bundle`, `baseline_regenerates_the_bodies_it_needs`, `web_platform`, `web_global`)
- **27/27** pure-Rust crypto unit tests in `crates/crypto-host/node_crypto.rs` (including RFC 9106 Argon2d/Argon2i/Argon2id vectors)
- **1,026/1,026** `js_regressions` integration tests
- **9,375/9,375** Test262 (`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`) across 14 core suites (`language/module-code` 597, `built-ins/Promise` 1,280, `language/expressions/dynamic-import` 1,165, `built-ins/AsyncFunction` 36, `built-ins/Error` 116, `built-ins/Proxy` 607, `built-ins/Atomics` 760, `built-ins/SharedArrayBuffer` 208, `built-ins/AsyncGeneratorPrototype` 96, `built-ins/ArrayBuffer` 384, `built-ins/DataView` 1,100, `built-ins/FinalizationRegistry` 94, `built-ins/WeakRef` 58, `built-ins/TypedArray` 2,874)
- **34/46** built-in modules at 100% static ESM export parity with Node v24.22.2 (including `crypto`, `zlib`, `sqlite`, `wasi`, `dns`, `dns/promises`, `fs/promises`, `http`, `http2`, `https`, `module`, `tls`, `url`, `os`, `path`, `stream`, `events`, `buffer`, `timers`, `async_hooks`, `diagnostics_channel`, `util/types`)
- **8/8** Node v24.22.2 differential conformance suites (byte-identical stdout, including Argon2, Zstd bidirectional wire interop, `node:sqlite`, and `node:wasi`)
- **169 real unmodified npm packages** verified (including **30 direct unbundled ESM imports** straight from `node_modules` with zero bundler, plus Wasm-in-Wasm packages `hash-wasm` and `@resvg/resvg-wasm` and `drizzle-orm` over sandboxed `node:sqlite`):
  - Web frameworks, routers & SSR: `react` 19 + `react-dom/server` (`renderToString`, `renderToPipeableStream` over `node:stream`, `renderToReadableStream` over Web Streams), `vue` 3 + `@vue/server-renderer` (`renderToString`, `renderToNodeStream`, `renderToWebStream`), `preact` + `preact-render-to-string`, `hono`, `express` (including gzip POST via `body-parser`, SSE streaming, binary Buffer, 204/304/HEAD, multi-`Set-Cookie`, concurrent ALS), `koa` + `@koa/router`, `fastify`, `h3` (`h3/node` `toNodeHandler`), `itty-router`, `radix3`, `path-to-regexp`, `@trpc/server`, `ws` (RFC 6455 framing + handshake)
  - Databases, SQLite & caches (over sandboxed `node:sqlite` + virtual TCP + STARTTLS / RESP2 / MySQL v10): `drizzle-orm` (including `drizzle-orm/sqlite-proxy` over `node:sqlite`), `kysely`, `knex`, `postgres` (`postgres.js`), `pg` (`node-postgres`), `mysql2`, `ioredis`
  - Wasm-in-Wasm & native-addon replacements: `hash-wasm` (BLAKE3, xxHash64, SHA3-256, Argon2id), `@resvg/resvg-wasm` (Rust SVG-to-PNG renderer)
  - Cloud, AI, Auth, HTTP & Payments SDKs: `stripe` (webhooks + Fetch + default `NodeHttpClient` over `node:https`), `axios` (`adapter: 'http'` over `node:https` + `adapter: 'fetch'`), `form-data`, `@octokit/rest`, `better-auth` (`@oslojs/crypto`, `@oslojs/encoding`), `iron-session`, `aws4`, Vercel `ai`, `openai` (JSON + SSE streaming), `@anthropic-ai/sdk`, `@supabase/supabase-js`, `resend`, `@aws-sdk/client-s3`, `@smithy/signature-v4`, `@aws-crypto/sha256-js`, `aws4fetch`, `oauth4webapi`
  - Crypto, Auth, Schemas & State: `jose` (v5.10.0 unbundled JWS+JWE + v6.3.0), `jsonwebtoken`, `bcryptjs`, `otpauth`, `speakeasy`, `@paralleldrive/cuid2`, `ksuid`, `sqids`, `bs58`, `@noble/hashes`, `@noble/curves`, `tweetnacl`, `node-forge`, `zod`, `valibot`, `@sinclair/typebox`, `yup`, `ajv` + `ajv-formats`, `joi`, `graphql`, `effect`, `rxjs`, `xstate`
  - Documents, Images, Archives, Compilers, Mail, Streams & Utilities: `nodemailer` (MIME + attachments + DKIM RSA-SHA256 + IDN punycode), `archiver`, `exceljs`, `fflate`, `pngjs`, `qrcode`, `pdf-lib`, `jszip`, `tar-stream`, `busboy`, `postcss`, `@babel/parser`, `acorn`, `terser`, `css-tree`, `svgo`, `katex`, `jsonata`, `fast-json-stringify`, `cbor-x`, `avsc`, `bson`, `@msgpack/msgpack`, `cheerio`, `linkedom`, `htmlparser2`, `sanitize-html`, `marked`, `markdown-it`, `micromark`, `unified` + `remark-parse` + `remark-html`, `turndown`, `gray-matter`, `highlight.js`, `handlebars`, `liquidjs`, `ejs`, `pug`, `mustache`, `nunjucks`, `eta`, `i18next`, `protobufjs`, `yaml`, `js-yaml`, `smol-toml`, `ini`, `json5`, `jsonc-parser`, `fast-xml-parser`, `xml2js`, `xmlbuilder2`, `csv-parse`, `csv-stringify`, `papaparse`, `eventsource-parser`, `winston`, `pino`, `debug`, `dotenv`, `commander`, `yargs`, `chalk`, `picocolors`, `semver`, `uuid`, `nanoid`, `ulid`, `lru-cache`, `node-cache`, `superjson`, `devalue`, `destr`, `ohash`, `defu`, `ufo`, `qs`, `cookie`, `tough-cookie`, `sqlstring`, `mime`, `mime-types`, `ms`, `immer`, `decimal.js`, `moment`, `dayjs`, `luxon`, `date-fns`, `rrule`, `lodash-es`, `ramda`, `ts-pattern`, `he`, `diff`, `minimatch`, `picomatch`, `slugify`, `change-case`, `p-limit`, `cron-parser`
