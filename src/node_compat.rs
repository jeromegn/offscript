//! Opt-in Node.js compatibility layer (`JavascriptOptions::node_compat`).
//!
//! Script runtimes only. When disabled, `configure` removes every `fs_node_`
//! native, global and `offscript:node` import, and `fs_tick_poll`,
//! `fs_immediate_poll` and `fs_batch_poll` keep their constant-zero bodies. When
//! enabled, the prelude (`PRELUDE_SOURCE`) installs `Buffer`, `process`, `setImmediate`,
//! `clearImmediate` and `global`, and `node:` built-in modules resolve to the
//! embedded sources below before the host's module loader is asked.
//!
//! Guest interface (`__es`, src/ecmascript/mod.rs):
//! - `node_env()`: JSON text `[["KEY","VALUE"],...]`, or null when empty.
//! - `node_cwd()`: the host's working directory, or null.
//! - `node_hrtime()`: `[seconds, nanoseconds]` of a per-Store monotonic clock.
//! - `node_write_std(fd, view)`: writes a Uint8Array (or subclass) to fd 1/2;
//!   false when the view is detached/shared/not a Uint8Array or the host has
//!   no sink.
//! - `node_tick_push(fn, count, a, b)` / `node_tick_push_all(fn, ...args)`:
//!   queue a `process.nextTick` callback with up to two, or any number of,
//!   arguments. The microtask drain runs every queued tick, each in the
//!   AsyncLocalStorage frame that queued it: before the first job, whenever
//!   the job queue empties, and after each task (timer/atomics wake-up)
//!   before that task's microtasks.
//! - `node_events_add(emitter, type, fn)` / `node_events_remove(...)`:
//!   EventEmitter's `on` and `removeListener` for an event with no other
//!   listener on an ordinary emitter; false leaves the call to JavaScript.
//! - `node_set_immediate(fn)`: the drain calls `fn()` once, as a task, when no
//!   tick or job is left and before any other task or rejection report.
//! - `node_start_immediates(fn)`: the drain calls `fn()` once, as a task, where
//!   it would otherwise ask the host for a due timer. The result is -1, or the
//!   delay of the timer the caller must use instead.
//! - `node_last_error()`: the message of the last failed zlib/crypto host
//!   call (taken once), or null.
//! - `node_zlib_*` (zlib_host.rs) and `node_crypto_bind`/`node_crypto_call`
//!   (crypto_host.rs): byte arguments are attached, non-shared views (or
//!   null); results are null, a signed Number (a status or `-code`), a new
//!   Uint8Array, or an opaque handle object; `node_zlib_crc32` returns an
//!   unsigned 32-bit Number.
//! - `node_type_of(value)`: the util.types brand tag of an object
//!   (mod_util_types.js), from internal slots; Proxies report 23 and module
//!   namespaces (whose handler inherits the object src/modules.js passes to
//!   `node_namespace_brand(object)`) 38.
//! - `node_crypto_key_raw(key, length)` / `node_crypto_key_der(key, 1|2)`:
//!   an extractable CryptoKey's secret bytes or SPKI/PKCS #8 DER (an
//!   ArrayBuffer), for `KeyObject.from`.
//! - `node_async_frame_get()` / `node_async_frame_set(frame)`: the current
//!   AsyncLocalStorage frame. `configure` routes the job owner hooks to it,
//!   so promise jobs, async resumptions, tasks and timers run in the frame
//!   current when they were registered.
use crate::embedding::Host;
use wasmtime::{AnyRef, AsContextMut, Caller, Linker, Rooted};

/// TypeScript declarations of the Node.js compatibility surface.
pub const NODE_COMPAT_DTS: &str = include_str!("node_compat.d.ts");

/// Web Platform globals enabled by `node_compat` when compiling non-HTTP
/// TypeScript (`--mode js --node-compat`), where `http/host.d.ts` is not
/// loaded. Kept separate from `NODE_COMPAT_DTS` so `NODE_COMPAT_DTS` stays
/// conflict-free alongside `http/host.d.ts`.
pub(crate) const NODE_WEB_GLOBALS_DTS: &str = r#"
declare class TextEncoder {
  readonly encoding: string;
  encode(input?: string): Uint8Array<ArrayBuffer>;
  encodeInto(source: string, destination: Uint8Array): { read: number; written: number };
}
declare class TextDecoder {
  constructor(label?: string, options?: { fatal?: boolean; ignoreBOM?: boolean });
  readonly encoding: string;
  readonly fatal: boolean;
  readonly ignoreBOM: boolean;
  decode(input?: ArrayBufferLike | ArrayBufferView, options?: { stream?: boolean }): string;
}
declare class DOMException extends Error {
  constructor(message?: string, name?: string);
  readonly code: number;
}
declare class AbortSignal extends EventTarget {
  readonly aborted: boolean;
  readonly reason: unknown;
  onabort: ((event: Event) => void) | null;
  throwIfAborted(): void;
  static abort(reason?: unknown): AbortSignal;
  static timeout(milliseconds: number): AbortSignal;
  static any(signals: Iterable<AbortSignal>): AbortSignal;
}
declare class AbortController {
  readonly signal: AbortSignal;
  abort(reason?: unknown): void;
}
declare function setTimeout<TArgs extends unknown[]>(
  callback: (...args: TArgs) => void,
  delay?: number,
  ...args: TArgs
): NodeJS.Timeout;
declare function clearTimeout(id: NodeJS.Timeout | number | undefined): void;
declare class URLSearchParams implements Iterable<[string, string]> {
  constructor(init?: string | Record<string, string> | Iterable<[string, string]> | URLSearchParams);
  readonly size: number;
  append(name: string, value: string): void;
  delete(name: string, value?: string): void;
  get(name: string): string | null;
  getAll(name: string): string[];
  has(name: string, value?: string): boolean;
  set(name: string, value: string): void;
  sort(): void;
  toString(): string;
  entries(): IterableIterator<[string, string]>;
  keys(): IterableIterator<string>;
  values(): IterableIterator<string>;
  [Symbol.iterator](): IterableIterator<[string, string]>;
  forEach(callback: (value: string, key: string, parent: URLSearchParams) => void, thisArg?: unknown): void;
}
declare class URL {
  constructor(input: string | URL, base?: string | URL);
  href: string;
  readonly origin: string;
  protocol: string;
  username: string;
  password: string;
  host: string;
  hostname: string;
  port: string;
  pathname: string;
  search: string;
  hash: string;
  readonly searchParams: URLSearchParams;
  toString(): string;
  toJSON(): string;
  static canParse(input: string | URL, base?: string | URL): boolean;
  static parse(input: string | URL, base?: string | URL): URL | null;
}
type HeadersInit = Headers | Record<string, string> | ReadonlyArray<[string, string]>;
declare class Headers implements Iterable<[string, string]> {
  constructor(init?: HeadersInit);
  append(name: string, value: string): void;
  delete(name: string): void;
  get(name: string): string | null;
  getSetCookie(): string[];
  has(name: string): boolean;
  set(name: string, value: string): void;
  forEach(callback: (value: string, key: string, parent: Headers) => void, thisArg?: unknown): void;
  entries(): IterableIterator<[string, string]>;
  keys(): IterableIterator<string>;
  values(): IterableIterator<string>;
  [Symbol.iterator](): IterableIterator<[string, string]>;
}
declare class Blob {
  constructor(
    blobParts?: ReadonlyArray<string | ArrayBufferLike | ArrayBufferView | Blob>,
    options?: { type?: string; endings?: "transparent" | "native" },
  );
  readonly size: number;
  readonly type: string;
  arrayBuffer(): Promise<ArrayBuffer>;
  bytes(): Promise<Uint8Array<ArrayBuffer>>;
  text(): Promise<string>;
  slice(start?: number, end?: number, contentType?: string): Blob;
  stream(): unknown;
}

declare class File extends Blob {
  constructor(
    fileBits: ReadonlyArray<string | ArrayBufferLike | ArrayBufferView | Blob>,
    fileName: string,
    options?: { type?: string; endings?: "transparent" | "native"; lastModified?: number },
  );
  readonly name: string;
  readonly lastModified: number;
}

declare class FormData implements Iterable<[string, string | File]> {
  append(name: string, value: string | Blob, fileName?: string): void;
  delete(name: string): void;
  get(name: string): string | File | null;
  getAll(name: string): Array<string | File>;
  has(name: string): boolean;
  set(name: string, value: string | Blob, fileName?: string): void;
  forEach(callback: (value: string | File, key: string, parent: FormData) => void, thisArg?: unknown): void;
  entries(): IterableIterator<[string, string | File]>;
  keys(): IterableIterator<string>;
  values(): IterableIterator<string | File>;
  [Symbol.iterator](): IterableIterator<[string, string | File]>;
}

declare class WritableStream<W = unknown> {
  constructor(
    underlyingSink?: {
      start?: (controller: { error(e?: unknown): void; readonly signal: unknown }) => void | Promise<void>;
      write?: (chunk: W, controller: { error(e?: unknown): void; readonly signal: unknown }) => void | Promise<void>;
      close?: () => void | Promise<void>;
      abort?: (reason?: unknown) => void | Promise<void>;
    },
    strategy?: { highWaterMark?: number; size?: (chunk: W) => number },
  );
  readonly locked: boolean;
  abort(reason?: unknown): Promise<void>;
  close(): Promise<void>;
  getWriter(): {
    readonly closed: Promise<void>;
    readonly desiredSize: number | null;
    readonly ready: Promise<void>;
    abort(reason?: unknown): Promise<void>;
    close(): Promise<void>;
    releaseLock(): void;
    write(chunk?: W): Promise<void>;
  };
}

declare class TransformStream<I = unknown, O = unknown> {
  constructor(
    transformer?: {
      start?: (controller: { enqueue(chunk?: O): void; error(reason?: unknown): void; terminate(): void; readonly desiredSize: number | null }) => void | Promise<void>;
      transform?: (chunk: I, controller: { enqueue(chunk?: O): void; error(reason?: unknown): void; terminate(): void; readonly desiredSize: number | null }) => void | Promise<void>;
      flush?: (controller: { enqueue(chunk?: O): void; error(reason?: unknown): void; terminate(): void; readonly desiredSize: number | null }) => void | Promise<void>;
    },
    writableStrategy?: { highWaterMark?: number; size?: (chunk: I) => number },
    readableStrategy?: { highWaterMark?: number; size?: (chunk: O) => number },
  );
  readonly readable: unknown;
  readonly writable: WritableStream<I>;
}

declare class ReadableStream<R = Uint8Array<ArrayBuffer>> {
  constructor(
    source?: {
      type?: "bytes";
      start?: (controller: { enqueue(chunk?: R): void; close(): void; error(e?: unknown): void; readonly desiredSize: number | null }) => void | Promise<void>;
      pull?: (controller: { enqueue(chunk?: R): void; close(): void; error(e?: unknown): void; readonly desiredSize: number | null }) => void | Promise<void>;
      cancel?: (reason?: unknown) => void | Promise<void>;
    },
    strategy?: { highWaterMark?: number; size?: (chunk: R) => number },
  );
  readonly locked: boolean;
  cancel(reason?: unknown): Promise<void>;
  getReader(): {
    readonly closed: Promise<void>;
    cancel(reason?: unknown): Promise<void>;
    read(): Promise<{ done: false; value: R } | { done: true; value?: undefined }>;
    releaseLock(): void;
  };
  pipeThrough<T>(transform: { readable: ReadableStream<T>; writable: WritableStream<R> }, options?: { preventClose?: boolean; preventAbort?: boolean; preventCancel?: boolean; signal?: AbortSignal }): ReadableStream<T>;
  pipeTo(destination: WritableStream<R>, options?: { preventClose?: boolean; preventAbort?: boolean; preventCancel?: boolean; signal?: AbortSignal }): Promise<void>;
  tee(): [ReadableStream<R>, ReadableStream<R>];
  [Symbol.asyncIterator](): AsyncIterableIterator<R>;
}
type BodyInit = string | ArrayBufferLike | ArrayBufferView | Blob | FormData | URLSearchParams | ReadableStream<Uint8Array>;
interface RequestInit {
  method?: string;
  headers?: HeadersInit;
  body?: BodyInit | null;
  signal?: AbortSignal | null;
  redirect?: "follow" | "error" | "manual";
  duplex?: "half";
}
interface ResponseInit {
  status?: number;
  statusText?: string;
  headers?: HeadersInit;
}
declare class Request {
  constructor(input: string | URL | Request, init?: RequestInit);
  readonly url: string;
  readonly method: string;
  readonly headers: Headers;
  readonly signal: AbortSignal;
  readonly body: ReadableStream<Uint8Array<ArrayBuffer>> | null;
  readonly bodyUsed: boolean;
  readonly redirect: "follow" | "error" | "manual";
  clone(): Request;
  arrayBuffer(): Promise<ArrayBuffer>;
  blob(): Promise<Blob>;
  bytes(): Promise<Uint8Array<ArrayBuffer>>;
  formData(): Promise<FormData>;
  json(): Promise<any>;
  text(): Promise<string>;
}
declare class Response {
  constructor(body?: BodyInit | null, init?: ResponseInit);
  readonly status: number;
  readonly statusText: string;
  readonly ok: boolean;
  readonly url: string;
  readonly redirected: boolean;
  readonly type: string;
  readonly headers: Headers;
  readonly body: ReadableStream<Uint8Array<ArrayBuffer>> | null;
  readonly bodyUsed: boolean;
  clone(): Response;
  arrayBuffer(): Promise<ArrayBuffer>;
  blob(): Promise<Blob>;
  bytes(): Promise<Uint8Array<ArrayBuffer>>;
  formData(): Promise<FormData>;
  json(): Promise<any>;
  text(): Promise<string>;
  static error(): Response;
  static redirect(url: string | URL, status?: number): Response;
  static json(data: unknown, init?: ResponseInit): Response;
}
declare function fetch(input: string | URL | Request, init?: RequestInit): Promise<Response>;
"#;

/// `NODE_COMPAT_DTS`, for embedders preferring a function.
pub fn node_compat_dts() -> &'static str {
    NODE_COMPAT_DTS
}

/// Global prelude: events, Buffer, timers (setImmediate), process.
pub(crate) const PRELUDE_SOURCE: &str = concat!(
    include_str!("node_compat/prelude_events.js"),
    "\n",
    include_str!("node_compat/prelude_buffer.js"),
    "\n",
    include_str!("node_compat/prelude_timers.js"),
    "\n",
    include_str!("node_compat/prelude_process.js"),
    "\n",
    include_str!("node_compat/prelude_perf_hooks.js"),
);

/// Built-in modules: (bare name, canonical key, ES module source).
const BUILTINS: &[(&str, &str, &str)] = &[
    ("buffer", "node:buffer", include_str!("node_compat/mod_buffer.js")),
    ("events", "node:events", include_str!("node_compat/mod_events.js")),
    ("path", "node:path", include_str!("node_compat/mod_path.js")),
    ("path/posix", "node:path/posix", include_str!("node_compat/mod_path_posix.js")),
    ("path/win32", "node:path/win32", include_str!("node_compat/mod_path_win32.js")),
    ("url", "node:url", include_str!("node_compat/mod_url.js")),
    ("querystring", "node:querystring", include_str!("node_compat/mod_querystring.js")),
    ("string_decoder", "node:string_decoder", include_str!("node_compat/mod_string_decoder.js")),
    ("assert", "node:assert", include_str!("node_compat/mod_assert.js")),
    ("assert/strict", "node:assert/strict", include_str!("node_compat/mod_assert_strict.js")),
    ("timers", "node:timers", include_str!("node_compat/mod_timers.js")),
    ("timers/promises", "node:timers/promises", include_str!("node_compat/mod_timers_promises.js")),
    ("process", "node:process", include_str!("node_compat/mod_process.js")),
    ("crypto", "node:crypto", include_str!("node_compat/mod_crypto.js")),
    ("zlib", "node:zlib", include_str!("node_compat/mod_zlib.js")),
    ("util", "node:util", include_str!("node_compat/mod_util.js")),
    ("util/types", "node:util/types", include_str!("node_compat/mod_util_types.js")),
    ("async_hooks", "node:async_hooks", include_str!("node_compat/mod_async_hooks.js")),
    ("diagnostics_channel", "node:diagnostics_channel", include_str!("node_compat/mod_diagnostics_channel.js")),
    ("stream", "node:stream", include_str!("node_compat/mod_stream.js")),
    ("stream/web", "node:stream/web", include_str!("node_compat/mod_stream_web.js")),
    ("stream/promises", "node:stream/promises", include_str!("node_compat/mod_stream_promises.js")),
    ("stream/consumers", "node:stream/consumers", include_str!("node_compat/mod_stream_consumers.js")),
    ("http", "node:http", include_str!("node_compat/mod_http.js")),
    ("https", "node:https", include_str!("node_compat/mod_https.js")),
    ("net", "node:net", include_str!("node_compat/mod_net.js")),
    ("tls", "node:tls", include_str!("node_compat/mod_tls.js")),
    ("dns", "node:dns", include_str!("node_compat/mod_dns.js")),
    ("dns/promises", "node:dns/promises", include_str!("node_compat/mod_dns_promises.js")),
    ("fs", "node:fs", include_str!("node_compat/mod_fs.js")),
    ("fs/promises", "node:fs/promises", include_str!("node_compat/mod_fs_promises.js")),
    ("os", "node:os", include_str!("node_compat/mod_os.js")),
    ("perf_hooks", "node:perf_hooks", include_str!("node_compat/mod_perf_hooks.js")),
    ("constants", "node:constants", include_str!("node_compat/mod_constants.js")),
    ("module", "node:module", include_str!("node_compat/mod_module.js")),
    ("tty", "node:tty", include_str!("node_compat/mod_tty.js")),
    ("console", "node:console", include_str!("node_compat/mod_console.js")),
    ("worker_threads", "node:worker_threads", include_str!("node_compat/mod_worker_threads.js")),
    ("inspector", "node:inspector", include_str!("node_compat/mod_inspector.js")),
    ("v8", "node:v8", include_str!("node_compat/mod_v8.js")),
    ("vm", "node:vm", include_str!("node_compat/mod_vm.js")),
    ("punycode", "node:punycode", include_str!("node_compat/mod_punycode.js")),
    ("child_process", "node:child_process", include_str!("node_compat/mod_child_process.js")),
    ("http2", "node:http2", include_str!("node_compat/mod_http2.js")),
    ("readline", "node:readline", include_str!("node_compat/mod_readline.js")),
    ("readline/promises", "node:readline/promises", include_str!("node_compat/mod_readline_promises.js")),
    ("sqlite", "node:sqlite", include_str!("node_compat/mod_sqlite.js")),
    ("wasi", "node:wasi", include_str!("node_compat/mod_wasi.js")),
];

/// Whether Offscript provides a built-in module for this specifier when
/// Node.js compatibility is enabled.
pub fn is_builtin(specifier: &str) -> bool {
    resolve_builtin(specifier).is_some()
}

/// The canonical `node:` key and ES module source of a built-in module named
/// by `node:<name>` or a bare `<name>`.
pub(crate) fn resolve_builtin(specifier: &str) -> Option<(&'static str, &'static str)> {
    let name = specifier.strip_prefix("node:").unwrap_or(specifier);
    BUILTINS
        .iter()
        .find(|(bare, _, _)| *bare == name)
        .map(|&(_, key, source)| (key, source))
}

/// Whether `source` is trusted runtime text of this layer.
pub(crate) fn is_source(source: &str) -> bool {
    let same = |runtime: &str| {
        runtime.len() == source.len() && (runtime.as_ptr() == source.as_ptr() || runtime == source)
    };
    same(PRELUDE_SOURCE) || BUILTINS.iter().any(|(_, _, module)| same(module))
}

/// The layer is opt-in and belongs to Script runtimes (and whole programs).
#[cfg(not(offscript_compact))]
pub(crate) fn enabled(
    options: crate::JavascriptOptions,
    variant: Option<crate::units::Variant>,
) -> bool {
    options.node_compat && matches!(variant, None | Some(crate::units::Variant::Script))
}

const PREFIX: &str = "fs_node_";

/// Keep or remove the `fs_node_` natives (vendor/jawsm/src/wasm.rs). Disabled
/// removes them with their imports and globals; enabled routes the drain's
/// `fs_tick_poll` hook to the nextTick queue (`fs_node_tick_run`),
/// `fs_immediate_poll` and `fs_batch_poll` to its setImmediate batches, and the
/// job owner hooks to the AsyncLocalStorage frame.
#[cfg(not(offscript_compact))]
pub(crate) fn configure(module: &mut tarnik_ast::WatModule, enabled: bool) -> anyhow::Result<()> {
    if !enabled {
        module.imports.retain(|(_, _, ty)| {
            !matches!(ty, tarnik_ast::WasmType::Func { name: Some(name), .. }
                if name.trim_start_matches('$').starts_with(PREFIX))
        });
        module.retain_functions(|f| !f.name.starts_with(PREFIX));
        module.globals.retain(|name, _| !name.trim_start_matches('$').starts_with(PREFIX));
        return Ok(());
    }
    // A whole-program build may already have pruned an unselected group.
    if module.get_function("fs_node_tick_run").is_none() {
        return Ok(());
    }
    let poll = module
        .get_function_mut("fs_tick_poll")
        .ok_or_else(|| anyhow::anyhow!("runtime lacks fs_tick_poll"))?;
    poll.set_body(vec![tarnik_ast::WatInstruction::call("$fs_node_tick_run")]);
    let immediate_fn = if module.get_function("fs_node_immediate_or_flush").is_some() {
        "$fs_node_immediate_or_flush"
    } else {
        "$fs_node_immediate_run"
    };
    module
        .get_function_mut("fs_immediate_poll")
        .ok_or_else(|| anyhow::anyhow!("runtime lacks fs_immediate_poll"))?
        .set_body(vec![tarnik_ast::WatInstruction::call(immediate_fn)]);
    module
        .get_function_mut("fs_batch_poll")
        .ok_or_else(|| anyhow::anyhow!("runtime lacks fs_batch_poll"))?
        .set_body(vec![tarnik_ast::WatInstruction::call("$fs_node_batch_run")]);
    if module.get_function("fs_node_owner_get").is_some() {
        use tarnik_ast::WatInstruction as W;
        let get = module
            .get_function_mut("fs_job_owner_get")
            .ok_or_else(|| anyhow::anyhow!("runtime lacks fs_job_owner_get"))?;
        get.set_body(vec![W::call("$fs_node_owner_get")]);
        let set = module
            .get_function_mut("fs_job_owner_set")
            .ok_or_else(|| anyhow::anyhow!("runtime lacks fs_job_owner_set"))?;
        set.set_body(vec![W::local_get("$owner"), W::call("$fs_node_owner_set")]);
    }
    if module.get_function("fs_node_tcp_deliver").is_some()
        && !module.exports.iter().any(|(name, _, _)| name == "offscript.node.tcp_deliver")
    {
        module.add_export("offscript.node.tcp_deliver", "func", "$fs_node_tcp_deliver");
    }
    if module.get_function("fs_node_tcp_deliver_drain").is_some()
        && !module.exports.iter().any(|(name, _, _)| name == "offscript.node.tcp_deliver_drain")
    {
        module.add_export("offscript.node.tcp_deliver_drain", "func", "$fs_node_tcp_deliver_drain");
    }
    // Hosts deliver socket events between turns and then drain microtasks
    // and `process.nextTick`s; whole-program builds export no `func/*`, while
    // split runtimes add `func/fs_promise_drain` later in `units.rs`.
    if module.get_function("fs_node_tcp_deliver").is_some()
        && !module.exports.iter().any(|(name, _, _)| name == "offscript.node.promise_drain")
    {
        module.add_export("offscript.node.promise_drain", "func", "$fs_promise_drain");
    }
    Ok(())
}

/// Per-Store state, created on first use (`embedding::State::node_state_mut`).
#[derive(Default)]
pub(crate) struct NodeState {
    /// Origin of `process.hrtime`, set by its first call.
    epoch: Option<std::time::Instant>,
    /// UTF-16LE text awaiting `take`; released as soon as it is transferred.
    pending: Vec<u8>,
    /// Message of the last failed zlib/crypto/io host call, until
    /// `node_last_error` takes it.
    pub(crate) last_error: Option<String>,
    /// node:zlib streaming contexts.
    pub(crate) zlib: zlib_host::ZlibState,
    /// node:crypto host state.
    pub(crate) crypto: crypto_host::CryptoState,
    /// node:net / node:tls / node:dns / node:fs virtual I/O state.
    pub(crate) io: io_host::IoState,
    /// node:sqlite sandboxed database & statement state.
    pub(crate) sqlite: sqlite_host::SqliteState,
}

impl NodeState {
    pub(crate) fn set_last_error(&mut self, msg: String) {
        self.last_error = Some(msg);
    }

    pub(crate) fn take_last_error(&mut self) -> Option<String> {
        self.last_error.take()
    }
}

/// Largest host text transferred to the guest (UTF-16 bytes).
const MAX_TEXT_BYTES: usize = 64 << 20;
/// Bytes copied per host write from GC storage; bounds the temporary buffer.
const WRITE_CHUNK: usize = 64 << 10;

/// Host text: returns `units << 2 | two_byte | ascii << 1`, or -1 for none.
fn text<T: Host>(mut caller: Caller<'_, T>, kind: i32) -> wasmtime::Result<i32> {
    caller.data_mut().runtime_charge(0)?;
    let value = match kind {
        0 => {
            let vars = caller.data().env_vars();
            if vars.is_empty() { None } else { Some(serde_json::to_string(&vars)?) }
        }
        1 => caller.data().cwd(),
        2 => caller.data_mut().offscript_mut().node_state_mut().take_last_error(),
        3 => {
            let argv = caller.data().argv();
            if argv.is_empty() { None } else { Some(serde_json::to_string(&argv)?) }
        }
        _ => None,
    };
    let state = caller.data_mut().offscript_mut().node_state_mut();
    state.pending = Vec::new();
    let Some(value) = value else { return Ok(-1) };
    let mut units = 0usize;
    let (mut wide, mut ascii) = (false, true);
    for unit in value.encode_utf16() {
        units += 1;
        wide |= unit > 0xff;
        ascii &= unit < 0x80;
    }
    wasmtime::ensure!(units * 2 <= MAX_TEXT_BYTES, "Node.js host text is too large");
    caller.data_mut().runtime_charge(units * 2)?;
    let mut bytes = Vec::with_capacity(units * 2);
    bytes.extend(value.encode_utf16().flat_map(u16::to_le_bytes));
    caller.data_mut().offscript_mut().node_state_mut().pending = bytes;
    Ok(((units as i32) << 2) | i32::from(wide) | (i32::from(ascii) << 1))
}

/// Fill the guest's UTF-16 array with the text the last `text` call staged.
fn take<T: Host>(mut caller: Caller<'_, T>, units: Option<Rooted<AnyRef>>) -> wasmtime::Result<()> {
    caller.data_mut().runtime_charge(0)?;
    let pending = std::mem::take(&mut caller.data_mut().offscript_mut().node_state_mut().pending);
    let array = units
        .and_then(|units| units.as_array(&caller).ok().flatten())
        .ok_or_else(|| wasmtime::format_err!("Node.js text target"))?;
    wasmtime::ensure!(array.len(&caller)? as usize * 2 == pending.len(), "Node.js text length");
    array.offscript_write_i16_bytes(&mut caller, 0, &pending)
}

/// Nanoseconds since this Store's first `hrtime` call.
fn hrtime<T: Host>(mut caller: Caller<'_, T>) -> wasmtime::Result<i64> {
    caller.data_mut().runtime_charge(0)?;
    let state = caller.data_mut().offscript_mut().node_state_mut();
    let epoch = *state.epoch.get_or_insert_with(std::time::Instant::now);
    Ok(i64::try_from(epoch.elapsed().as_nanos()).unwrap_or(i64::MAX))
}

/// Write `length` bytes of guest storage from `offset` to the host's fd 1/2.
/// Storage is an `ArrayBufferBytes` GC array or a `LinearBytes` record.
fn write_std<T: Host>(
    mut caller: Caller<'_, T>,
    fd: i32,
    storage: Option<Rooted<AnyRef>>,
    offset: i32,
    length: i32,
) -> wasmtime::Result<i32> {
    caller.data_mut().runtime_charge(0)?;
    if !matches!(fd, 1 | 2) || offset < 0 || length < 0 {
        return Ok(0);
    }
    let Some(storage) = storage else { return Ok(0) };
    let (from, count) = (offset as u32, length as u32);
    let end = from.checked_add(count).ok_or_else(|| wasmtime::format_err!("Node.js write range"))?;
    let runtime = caller.offscript_instance();
    // Whole-program modules without realm globals write as realm 0.
    let realm = crate::embedding::current_realm_id(&mut caller, runtime).unwrap_or(0);
    let fd = fd as u32;
    if let Some(array) = storage.as_array(&caller)? {
        wasmtime::ensure!(end <= array.len(&caller)?, "Node.js write range");
        if count == 0 {
            return Ok(i32::from(caller.data_mut().write_stdio(realm, fd, &[])));
        }
        let mut chunk = Vec::with_capacity((count as usize).min(WRITE_CHUNK));
        let mut at = from;
        while at < end {
            let next = end.min(at.saturating_add(WRITE_CHUNK as u32));
            caller.data_mut().runtime_charge((next - at) as usize)?;
            chunk.clear();
            array.with_i8_range(&mut caller, at..next, |bytes| chunk.extend_from_slice(bytes))?;
            if !caller.data_mut().write_stdio(realm, fd, &chunk) {
                return Ok(0);
            }
            at = next;
        }
        return Ok(1);
    }
    // LinearBytes { address, length, sentinel }: bytes in runtime memory.
    let Ok(record) = storage.unwrap_struct(&caller) else { return Ok(0) };
    let address = record.field(&mut caller, 0)?.unwrap_i32() as u32 as usize;
    wasmtime::ensure!(end <= record.field(&mut caller, 1)?.unwrap_i32() as u32, "Node.js linear range");
    let memory = caller
        .get_cached_export(export_key!("memory"))
        .and_then(wasmtime::Extern::into_memory)
        .ok_or_else(|| wasmtime::format_err!("missing runtime memory"))?;
    caller.data_mut().runtime_charge(count as usize)?;
    let (data, host) = memory.data_and_store_mut(caller.as_context_mut());
    let bytes = data
        .get(address..)
        .and_then(|data| data.get(from as usize..end as usize))
        .ok_or_else(|| wasmtime::format_err!("Node.js linear range"))?;
    Ok(i32::from(host.write_stdio(realm, fd, bytes)))
}

/// Link the `offscript:node` imports. Runtimes without the layer import none.
pub(crate) fn link<T: Host>(linker: &mut Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap("offscript:node", "text", text::<T>)?;
    linker.func_wrap("offscript:node", "take", take::<T>)?;
    linker.func_wrap("offscript:node", "hrtime", hrtime::<T>)?;
    linker.func_wrap("offscript:node", "write_std", write_std::<T>)?;
    zlib_host::link(linker)?;
    crypto_host::link(linker)?;
    io_host::link(linker)?;
    Ok(())
}

#[path = "node_compat/crypto_host.rs"]
mod crypto_host;
#[path = "node_compat/io_host.rs"]
mod io_host;
#[cfg(all(feature = "http", not(offscript_compact)))]
mod http_analysis;
#[cfg(any(feature = "http", offscript_compact))]
pub(crate) use io_host::http_server;
#[path = "node_compat/sqlite_host.rs"]
mod sqlite_host;
#[path = "node_compat/zlib_host.rs"]
mod zlib_host;

pub use io_host::{
    DnsRecord, FsDirEntry, FsError, FsMetadata, TcpConnectRequest, TcpId, deliver_tcp_connected,
    deliver_tcp_data, deliver_tcp_eof, deliver_tcp_error, deliver_tcp_tls_upgraded,
    retire_tcp_sockets,
};
pub use sqlite_host::SqliteStorage;

#[cfg(test)]
mod tests;
