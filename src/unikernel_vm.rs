//! Top-level Offscript KVM microVM CLI & live multi-tenant HTTP daemon
//! (`offscript vm prewarm|snapshot|run|serve`).
//!
//! Co-designed around `crates/unikernel` (1.36 MiB Ring-0 Wasmtime 50 AoT ELF
//! in Slot 0) and `crates/unikernel-vmm` (`L0 -> L1 -> L2` shippable CoW
//! snapshots, 1 `VMEXIT`/request serving, and ~11 µs stateless delta reset).

use anyhow::{Context, Result, bail, ensure};
#[cfg(test)]
use kvm_ioctls::Kvm;
use offscript_unikernel_abi::{
    CALL_F64_PAIR_TO_F64, CALL_OFFSCRIPT_RUN, CALL_UNIT_TO_F64, CALL_UNIT_TO_I32,
    CALL_UNIT_TO_UNIT, HOST_CAP_ALL, STATUS_OK,
};
use offscript_unikernel_vmm::host_capabilities::{
    default_intl_data_blob_ref, pack_default_tzif_blob,
};
use offscript_unikernel_vmm::snapshot::{
    MaterializedSnapshot, SnapshotLayer, WarmVm, sha256_bytes,
};
use offscript_unikernel_vmm::wasi_host::{WasiConfig, parse_embedded_script_sources};
use offscript_unikernel_vmm::{HugepageMode, RunRequest, UnikernelImage, run_cwasm_once};
use oxc_allocator::Allocator;
use oxc_ast::ast::{ExportDefaultDeclarationKind, Expression, Statement};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

pub(crate) const DEFAULT_SLOT3_SIZE: usize = 64 << 20;
pub(crate) const DEFAULT_GC_HEAP_BYTES: u64 = 2 << 20;
const NATIVE_SLOT3_SIZE: usize = 4 << 20;
const NATIVE_GC_HEAP_BYTES: u64 = 512 << 10;

// 3: `unikernel_fixed_gc_heap` (fixed GC heap + zero-bias card table).
// 4: `compiler_inlining(Inlining::Yes)` and the guest `Store`'s GC heap policy
//    (an `L0` snapshot captures the `Store`).
// 5: 64 MiB lazy Slot 3 default + guest GC telemetry / epoch-reset fields +
//    `unikernel_fixed_linear_memory` (primary linear memory 0 at
//    `0x0200_0000_0000`; auxiliary engines compiled without it).
// 6: unified Lane 1 + 2 + 3 (`FLAG_SLOT4_EGRESS = 1 << 14`, whole-program
//    `BulkStrings` exports & pre-L1 GC config, epilogue async/VmRequest fast paths).
// 7: direct `Variant::Http` (`offscript.http.dispatch` + `FSQ2` -> Slot 4 `FSB1`)
//    for `vm serve --whole-program`.
// 8: live Tier-2 cross-unit super-module & wide-call specialization.
// 9: ES module lazy `VmRequest`/`VmHeaders` graph check, deferred string/null
//    `Response` stream/headers, and fused `VM_HTTP_EPILOGUE` egress.
// 10: PropertyShape stores enumerable names and the native compiler uses
//     the revised GC safepoints and cast lowering.
// 11: native modules can read the reserved null header. Both the guest
// and all compiled engines must use the corresponding Wasmtime ABI.
const CACHE_FORMAT_VERSION: u32 = 11;
const SHARED_ENGINE_VERSION: &str = "engines.version";
const UKSNAP_MAGIC: [u8; 8] = *b"OFFSUKS1";
const UKSNAP_VERSION: u32 = 1;

/// Precompile Wasm to `.cwasm` matching the bare-metal `#![no_std]` Ring-0
/// `offscript-unikernel` `Engine` (explicitly disabling `wasm_threads`, which
/// Cargo feature unification enables in the host `offscript` binary).
pub(crate) fn precompile_for_unikernel(wasm: &[u8], gc_heap_initial_bytes: u64) -> Result<Vec<u8>> {
    precompile_for_unikernel_opts(wasm, gc_heap_initial_bytes, true)
}

/// Precompile an auxiliary engine module (`regex_engine`, `normalizer`,
/// `temporal`, `intl`) without `unikernel_fixed_linear_memory` so it loads its
/// imported memory base from `vmctx`.
pub(crate) fn precompile_aux_for_unikernel(
    wasm: &[u8],
    gc_heap_initial_bytes: u64,
) -> Result<Vec<u8>> {
    precompile_for_unikernel_opts(wasm, gc_heap_initial_bytes, false)
}

pub(crate) fn precompile_for_unikernel_opts(
    wasm: &[u8],
    gc_heap_initial_bytes: u64,
    fixed_linear_memory: bool,
) -> Result<Vec<u8>> {
    let mut config = wasmtime::Config::new();
    config
        .target("x86_64-unknown-none")
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    config
        .wasm_threads(false)
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_exceptions(true)
        .collector(wasmtime::Collector::Generational)
        .gc_heap_initial_size(gc_heap_initial_bytes)
        .offscript_host_entries_for_exports_only(true)
        .gc_heap_reservation(4 << 30)
        .gc_heap_guard_size(2 << 30)
        .gc_heap_reservation_for_growth(2 << 20)
        // Must match the guest `Engine` (`Tunables` are checked on load).
        .unikernel_fixed_gc_heap(true)
        .unikernel_fixed_linear_memory(fixed_linear_memory)
        .compiler_inlining(wasmtime::Inlining::Yes)
        .memory_init_cow(false)
        .memory_reservation(4 << 30)
        .memory_guard_size(2 << 30)
        .memory_reservation_for_growth(2 << 20)
        .signals_based_traps(true);

    unsafe {
        // Hardware NPT/EPT already isolates each tenant VM; strip Cranelift's
        // single-process Spectre `cmov` bounds-check dependency chains.
        config.cranelift_flag_set("enable_heap_access_spectre_mitigation", "false");
        config.cranelift_flag_set("enable_table_access_spectre_mitigation", "false");
        for flag in [
            "has_sse3",
            "has_ssse3",
            "has_sse41",
            "has_sse42",
            "has_popcnt",
            "has_cmpxchg16b",
            "has_avx",
            "has_avx2",
            "has_fma",
            "has_bmi1",
            "has_bmi2",
            "has_lzcnt",
        ] {
            config.cranelift_flag_enable(flag);
        }
    }

    let engine = wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    engine
        .precompile_module(wasm)
        .map_err(|e| anyhow::anyhow!("{e:#}"))
}

const VM_HELP: &str = "\
Offscript MicroVM — Bare-Metal Ring-0 Wasmtime AoT KVM Runner

Usage:
  offscript vm prewarm [--node-compat] [--cache-dir DIR] [--unikernel-elf PATH] [--force]
  offscript vm snapshot <entry.js|entry.mjs|entry.ts> -o <app.uksnap> [--mode js] [--http]
                        [--cache-dir DIR] [--unikernel-elf PATH]
  offscript vm run <entry.js|entry.mjs|entry.ts|app.wasm|app.cwasm|app.uksnap>
                   [--mode native|js] [--native] [--node-compat]
                   [--tiered] [--tier-threshold N] [--lazy] [--no-eval-tier0] [--module]
                   [--dir GUEST[:HOST]]... [--env KEY=VAL]... [--export NAME]
                   [--vm-stats] [--request PAYLOAD]
                   [--cache-dir DIR] [--unikernel-elf PATH] [-- ARGS...]
  offscript vm serve <server.js|server.mjs|server.ts|app.uksnap> [--listen IP:PORT]
                     [--workers N] [--stateless-reset] [--epoch-reset [auto|N]]
                     [--whole-program] [--gc-heap-mib N] [--gc-nursery-mib N|full]
                     [--turn-gc|--no-turn-gc] [--mode js]
                     [--cache-dir DIR] [--unikernel-elf PATH]

Commands:
  prewarm   Compile and cache Slot 0 runtime.cwasm + lazy engines and the
            L0 generic ES2025+ (or --node-compat) base snapshot under
            $OFFSCRIPT_CACHE_DIR/unikernel (or ~/.cache/offscript/unikernel).
  snapshot  Compile an ES2025+ script/server as a --link runtime unit, run top-level
            $init on L0 to HC_READY_FOR_REQUEST, and write a shippable .uksnap bundle.
            An ES module entry (imports or named exports) links its module graph,
            sibling files and node_modules packages included, during $init.
  run       Execute strict Native .ts, ES2025+ / --node-compat .js/.ts on cached
            L0 CoW, any .wasm/.cwasm (Offscript or standalone WASI), or a prebuilt
            .uksnap bundle inside a KVM microVM.
  serve     Run a multi-worker HTTP/1.1 server backed by core-pinned microVMs:
            each worker thread accepts on its own SO_REUSEPORT listener and runs
            its VM in-thread (HTTP handlers: the requests ready at once share one
            VM turn; --stateless-reset rewinds the VM after every reply and runs
            one request per turn; requires --features unikernel-vm,http).
";

/// JS HTTP bridge prelude injected before HTTP handler modules so `serve(...)`
/// works directly on the shared `Variant::Script` `L0` runtime (which already
/// carries `Request`, `Response`, `Headers`, `URL`, `TextEncoder`/`TextDecoder`).
const VM_HTTP_PRELUDE: &str = r#"
var __offscript_vm_handler = null;
function serve(handler) {
  if (typeof handler !== "function") {
    throw new TypeError("serve() expects a request handler function");
  }
  __offscript_vm_handler = handler;
}
"#;

/// JS HTTP bridge epilogue wiring `__offscript_vm_handler` or `export default`
/// onto `__es.module_host` for synchronous request turns over Slot 2/3.
///
/// Wire format (no JSON on the hot path; see `docs/unikernel-http-bridge.md`):
/// - Ingress: `L|E` + `METHOD\tURL\n` + `name\tvalue\n`* + `\n` + body. `L`
///   means the host verified that `URL` is already WHATWG-serialized and
///   `METHOD` needs no normalization, so a lazy `VmRequest` may return them
///   verbatim. A leading `{` is the legacy JSON framing (`vm run --request`).
/// - Egress: `STATUS\n` + `name\tvalue\n`* + `\n` + body.
/// - Binary ingress: `B` + `u32` head length + `METHOD\tURL\n` + headers +
///   raw body bytes. The guest bridge hands the body over as an `ArrayBuffer`
///   (`module_host(102, buf)`) before `module_host(100, "B" + head)`.
/// - Multi-tick turns (`docs/unikernel-http-streaming.md`): `100`/`101`
///   return egress text, `\0P` (pending: the host pumps the event loop and
///   polls `101`), or `\0B` + head when the body crosses as bytes (binary,
///   undeclared or non-UTF-8 content types, `ReadableStream`/SSE); `103`
///   then yields `Uint8Array` chunks, `\0P`, `\0E` (end) or `\0X` + error;
///   `104` abandons the in-flight response.
/// - Batch turns (`docs/vm-serve-request-batching.md`): `M` + (7-digit
///   length + `L`/`E` request)* runs the requests in order in one turn and
///   returns `200\nx-offscript-batch\tN[+];LEN,..\n\n` + each settled egress
///   followed by `\n` (`LEN` in UTF-16 units). The first request that does not
///   settle in its turn ends the batch (`+`); a later `C` ingress resumes it
///   with the same results as `100`, and the requests after it never start.
///
/// Performance notes:
/// - `VmRequest` (enabled by `__OFFSCRIPT_VM_LAZY_REQUEST__`, which the host
///   sets only when the handler source cannot brand-check or forward a
///   request) answers `method`/`url` from the ingress string, builds `headers`
///   on first use, and materializes one real `Request` for everything else.
/// - Responses serialize through the runtime's `__es.vm_egress` (status and
///   sorted header list without `Headers.forEach`; a body whose text is
///   already known, including an untouched stream re-wrapped from a string
///   body as `new Response(res.body, res)` does, is consumed without a
///   promise). Other bodies use `res.text()`; a pending one gets a second
///   microtask checkpoint before the turn yields. Body reads keep their order
///   relative to the request's `__fsDrain()` checkpoint.
/// - Fetch/URL classes are initialized during `$init`, so the `L1` template
///   already contains them and stateless resets do not re-initialize them.
const VM_HTTP_EPILOGUE: &str = r#"
if (!__offscript_vm_handler && typeof __offscript_vm_default !== "undefined") {
  if (typeof __offscript_vm_default === "function") {
    __offscript_vm_handler = __offscript_vm_default;
  } else if (__offscript_vm_default && typeof __offscript_vm_default.fetch === "function") {
    const __offscript_vm_obj = __offscript_vm_default;
    __offscript_vm_handler = function(req) { return __offscript_vm_obj.fetch(req); };
  }
}
if (__offscript_vm_handler) (function() {
  "use strict";
  const handler = __offscript_vm_handler;
  const lazyRequests = __OFFSCRIPT_VM_LAZY_REQUEST__;
  const RequestCtor = Request, ResponseCtor = Response, HeadersCtor = Headers;
  const PromiseCtor = Promise, PromiseThen = Promise.prototype.then;
  const vmEgress = typeof __es.vm_egress === "function" ? __es.vm_egress : undefined;
  const promiseState = __es.promise_state, promiseResult = __es.promise_result;
  const newPromise = __es.promise_new, fulfill = __es.promise_fulfill;
  const resolvePromise = __es.promise_resolve, rejectPromise = __es.promise_reject;
  const performThen = __es.promise_perform_then;
  const drain = __fsDrain;
  const timerScope = __es.vm_timer_scope;
  const noop = function() {};
  const TEXT_500 = "500\ncontent-type\ttext/plain;charset=UTF-8\n\n";
  // Markers are built (flat runtime strings, read by the host in one copy).
  const MARK = String.fromCharCode(0);
  const PENDING = MARK + "P", BYTES = MARK + "B", EOF = MARK + "E", FAIL = MARK + "X";
  const U8 = Uint8Array, AB = ArrayBuffer, isView = ArrayBuffer.isView;
  const encoder = new TextEncoder();
  const HDR_TOKEN = new U8(128);
  (function() {
    const extra = "!#$%&'*+-.^_`|~";
    for (let i = 0; i < extra.length; i++) { const c = extra.charCodeAt(i); HDR_TOKEN[c] = c; }
    for (let c = 48; c <= 57; c++) HDR_TOKEN[c] = c;
    for (let c = 97; c <= 122; c++) HDR_TOKEN[c] = c;
    for (let c = 65; c <= 90; c++) HDR_TOKEN[c] = c + 32;
  })();
  // In-flight state of the one request turn (module_host is not re-entrant).
  let ingressBody = null, turn = null, pendingText = null, stream = null;
  // The reply (PENDING, or BYTES + head) of the request that ended a batch
  // turn, returned again by the `C` ingress that resumes it.
  let deferred = null, deferredFast = null;

  function fulfilledPromise(v) { const p = newPromise(); fulfill(p, v); return p; }
  function resolvedValPromise(v) {
    const p = newPromise();
    if ((typeof v !== "object" && typeof v !== "function") || v === null) fulfill(p, v);
    else resolvePromise(p, v);
    return p;
  }
  function rejectedValPromise(e) { const p = newPromise(); rejectPromise(p, e); return p; }

  function describe(e) { return (e && e.stack) ? String(e.stack) : String(e); }
  function knownTextualCt(ct) {
    return ct === "application/json" ||
      ct === "text/plain;charset=UTF-8" || ct === "text/plain; charset=UTF-8" ||
      ct === "text/html; charset=UTF-8" || ct === "text/html;charset=UTF-8" ||
      ct === "application/json; charset=UTF-8" || ct === "application/json;charset=UTF-8" ||
      ct === "text/html; charset=utf-8" || ct === "text/html;charset=utf-8" ||
      ct === "text/plain; charset=utf-8" || ct === "text/plain;charset=utf-8" ||
      ct === "application/json; charset=utf-8" || ct === "application/json;charset=utf-8" ||
      ct === "application/javascript" || ct === "text/javascript";
  }
  // Whether a body declared as `ct` is UTF-8 text (sent as a string), as
  // opposed to bytes of any kind or a live stream (sent as `Uint8Array`s).
  function textual(ct) {
    if (knownTextualCt(ct)) return true;
    const c = ct.toLowerCase(), semi = c.indexOf(";");
    const essence = (semi < 0 ? c : c.slice(0, semi)).trim();
    if (essence === "text/event-stream" || essence.indexOf("ndjson") >= 0) return false;
    if (semi >= 0) {
      const at = c.indexOf("charset=", semi);
      if (at >= 0) {
        let cs = c.slice(at + 8);
        const end = cs.indexOf(";");
        if (end >= 0) cs = cs.slice(0, end);
        cs = cs.trim();
        if (cs.charCodeAt(0) === 34) cs = cs.slice(1, cs.length - 1);
        return cs === "utf-8" || cs === "utf8";
      }
    }
    // UTF-8 by definition without a charset parameter.
    return essence === "application/json" || essence.endsWith("+json") ||
      essence === "application/javascript" || essence === "text/javascript";
  }
  function bytesOf(v) {
    if (v instanceof U8) return v;
    if (typeof v === "string") return encoder.encode(v);
    if (v instanceof AB) return new U8(v);
    if (isView(v)) return new U8(v.buffer, v.byteOffset, v.byteLength);
    throw new TypeError("response body chunk is not a BufferSource or string");
  }
  function abandon() {
    timerScope(2);
    turn = null; pendingText = null; deferred = null; deferredFast = null;
    const s = stream;
    stream = null;
    if (s !== null) { try { s.reader.cancel().then(noop, noop); } catch (e) {} }
  }

  // Index of the blank line ending the header block that starts at `hs`.
  function headerEnd(raw, hs) {
    if (hs >= raw.length || raw.charCodeAt(hs) === 10) return hs;
    const e = raw.indexOf("\n\n", hs - 1);
    return e < 0 ? raw.length : e + 1;
  }
  function buildHeaders(raw, hs, he) {
    const h = new HeadersCtor();
    let i = hs;
    while (i < he) {
      let nl = raw.indexOf("\n", i);
      if (nl < 0 || nl > he) nl = he;
      const tab = raw.indexOf("\t", i);
      if (tab >= 0 && tab < nl) h.append(raw.slice(i, tab), raw.slice(tab + 1, nl));
      else h.append(raw.slice(i, nl), "");
      i = nl + 1;
    }
    return h;
  }
  function normHdrName(name) {
    const s = typeof name === "string" ? name : "" + name;
    const n = s.length;
    if (n === 0) throw new TypeError("Invalid header name");
    let upper = false;
    for (let i = 0; i < n; i++) {
      const c = s.charCodeAt(i);
      if (c >= 128) throw new TypeError("Invalid header name");
      const m = HDR_TOKEN[c];
      if (m === 0) throw new TypeError("Invalid header name");
      if (m !== c) upper = true;
    }
    return upper ? s.toLowerCase() : s;
  }
  function trimHdrSlice(raw, vs, ve) {
    while (vs < ve) {
      const c = raw.charCodeAt(vs);
      if (c !== 32 && c !== 9 && c !== 10 && c !== 13) break;
      vs++;
    }
    while (ve > vs) {
      const c = raw.charCodeAt(ve - 1);
      if (c !== 32 && c !== 9 && c !== 10 && c !== 13) break;
      ve--;
    }
    return raw.slice(vs, ve);
  }
  function makeRequest(url, method, raw, hs, headers) {
    const he = headerEnd(raw, hs);
    const hasBody = he + 1 < raw.length && method !== "GET" && method !== "HEAD";
    if (method === "GET" && he === hs && headers === undefined) return new RequestCtor(url);
    const init = { method: method };
    if (headers !== undefined) init.headers = headers;
    else if (he > hs) init.headers = buildHeaders(raw, hs, he);
    if (hasBody) init.body = raw.slice(he + 1);
    return new RequestCtor(url, init);
  }
  // `B` framing: headers from the string, body bytes from the stash.
  function makeBinaryRequest(raw) {
    const tab = raw.indexOf("\t"), nl = raw.indexOf("\n");
    const method = methodOf(raw, tab), url = raw.slice(tab + 1, nl);
    const body = ingressBody;
    ingressBody = null;
    const hs = nl + 1, he = headerEnd(raw, hs);
    const init = { method: method };
    if (he > hs) init.headers = buildHeaders(raw, hs, he);
    if (body !== null && body.byteLength > 0 && method !== "GET" && method !== "HEAD") init.body = body;
    return new RequestCtor(url, init);
  }

  // Lazy `Headers` view over `raw[hs..he]` (`name\tvalue\n` lines).
  class VmHeaders {
    #raw; #hs; #he; #real;
    constructor(raw, hs, he) {
      this.#raw = raw; this.#hs = hs; this.#he = he; this.#real = undefined;
    }
    static unwrap(h) { return h instanceof VmHeaders ? h.#materialize() : h; }
    static bindReal(h, real) { if (h instanceof VmHeaders) { h.#real = real; h.#raw = undefined; } }
    #materialize() {
      let h = this.#real;
      if (h === undefined) {
        h = buildHeaders(this.#raw, this.#hs, this.#he);
        this.#real = h;
        this.#raw = undefined;
      }
      return h;
    }
    get(name) {
      if (arguments.length === 0) throw new TypeError("Headers.get requires 1 argument");
      if (this.#real !== undefined) return this.#real.get(name);
      const key = normHdrName(name), klen = key.length;
      const raw = this.#raw, he = this.#he;
      let i = this.#hs, out = null;
      while (i < he) {
        let nl = raw.indexOf("\n", i);
        if (nl < 0 || nl > he) nl = he;
        if (i + klen < nl && raw.charCodeAt(i + klen) === 9) {
          let match = true;
          for (let j = 0; j < klen; j++) {
            let rc = raw.charCodeAt(i + j);
            if (rc >= 65 && rc <= 90) rc += 32;
            if (rc !== key.charCodeAt(j)) { match = false; break; }
          }
          if (match) {
            const val = trimHdrSlice(raw, i + klen + 1, nl);
            out = out === null ? val : out + ", " + val;
          }
        }
        i = nl + 1;
      }
      return out;
    }
    has(name) {
      if (arguments.length === 0) throw new TypeError("Headers.has requires 1 argument");
      if (this.#real !== undefined) return this.#real.has(name);
      const key = normHdrName(name), klen = key.length;
      const raw = this.#raw, he = this.#he;
      let i = this.#hs;
      while (i < he) {
        let nl = raw.indexOf("\n", i);
        if (nl < 0 || nl > he) nl = he;
        if (i + klen < nl && raw.charCodeAt(i + klen) === 9) {
          let match = true;
          for (let j = 0; j < klen; j++) {
            let rc = raw.charCodeAt(i + j);
            if (rc >= 65 && rc <= 90) rc += 32;
            if (rc !== key.charCodeAt(j)) { match = false; break; }
          }
          if (match) return true;
        }
        i = nl + 1;
      }
      return false;
    }
    append(name, value) { if (arguments.length < 2) throw new TypeError("Headers.append"); return this.#materialize().append(name, value); }
    set(name, value) { if (arguments.length < 2) throw new TypeError("Headers.set"); return this.#materialize().set(name, value); }
    delete(name) { if (arguments.length === 0) throw new TypeError("Headers.delete"); return this.#materialize().delete(name); }
    getSetCookie() { return this.#materialize().getSetCookie(); }
    forEach(cb, thisArg) { return this.#materialize().forEach(cb, thisArg); }
    keys() { return this.#materialize().keys(); }
    values() { return this.#materialize().values(); }
    entries() { return this.#materialize().entries(); }
  }
  const hProto = VmHeaders.prototype;
  Object.setPrototypeOf(hProto, HeadersCtor.prototype);
  const hNames = Object.getOwnPropertyNames(hProto);
  for (let i = 0; i < hNames.length; i++) {
    const d = Object.getOwnPropertyDescriptor(hProto, hNames[i]);
    if (hNames[i] === "constructor") d.value = HeadersCtor; else d.enumerable = true;
    Object.defineProperty(hProto, hNames[i], d);
  }
  Object.defineProperty(hProto, Symbol.iterator, {
    value: hProto.entries, writable: true, enumerable: false, configurable: true
  });

  // Lazy `Request` view over one ingress string (`L` framing only).
  class VmRequest {
    #raw; #method; #url; #hs; #he; #headers; #real; #used;
    constructor(raw, method, url, hs, he) {
      this.#raw = raw; this.#method = method; this.#url = url; this.#hs = hs; this.#he = he;
      this.#headers = undefined; this.#real = undefined; this.#used = false;
    }
    static unwrap(v) {
      if (v instanceof VmRequest) {
        try { return v.#request(); } catch (e) { return undefined; }
      }
      return undefined;
    }
    #end() {
      let he = this.#he;
      if (he < 0) { he = headerEnd(this.#raw, this.#hs); this.#he = he; }
      return he;
    }
    #request() {
      let r = this.#real;
      if (r === undefined) {
        const curHdrs = this.#headers;
        const realHdrs = curHdrs !== undefined ? VmHeaders.unwrap(curHdrs) : undefined;
        r = makeRequest(this.#url, this.#method, this.#raw, this.#hs, realHdrs);
        if (this.#used) r.text().then(noop, noop);
        this.#real = r;
        if (curHdrs === undefined) this.#headers = r.headers;
        else VmHeaders.bindReal(curHdrs, r.headers);
        this.#raw = undefined;
      }
      return r;
    }
    get method() { return this.#method; }
    get url() { return this.#url; }
    get headers() {
      let h = this.#headers;
      if (h === undefined) {
        h = new VmHeaders(this.#raw, this.#hs, this.#end());
        this.#headers = h;
      }
      return h;
    }
    get body() { return this.#request().body; }
    get bodyUsed() { return this.#real !== undefined ? this.#real.bodyUsed : this.#used; }
    get signal() { return this.#request().signal; }
    get destination() { return this.#request().destination; }
    get referrer() { return this.#request().referrer; }
    get referrerPolicy() { return this.#request().referrerPolicy; }
    get mode() { return this.#request().mode; }
    get credentials() { return this.#request().credentials; }
    get cache() { return this.#request().cache; }
    get redirect() { return this.#request().redirect; }
    get integrity() { return this.#request().integrity; }
    get keepalive() { return this.#request().keepalive; }
    get duplex() { return this.#request().duplex; }
    get isReloadNavigation() { return this.#request().isReloadNavigation; }
    get isHistoryNavigation() { return this.#request().isHistoryNavigation; }
    text() {
      if (this.#real === undefined && !this.#used && this.#raw !== undefined) {
        const raw = this.#raw, he = this.#end();
        const hasBody = he + 1 < raw.length && this.#method !== "GET" && this.#method !== "HEAD";
        if (hasBody) this.#used = true;
        return fulfilledPromise(hasBody ? raw.slice(he + 1) : "");
      }
      return this.#request().text();
    }
    json() {
      if (this.#real === undefined && !this.#used && this.#raw !== undefined) {
        const raw = this.#raw, he = this.#end();
        const hasBody = he + 1 < raw.length && this.#method !== "GET" && this.#method !== "HEAD";
        if (hasBody) this.#used = true;
        const body = hasBody ? raw.slice(he + 1) : "";
        try { return resolvedValPromise(JSON.parse(body)); } catch (e) { return rejectedValPromise(e); }
      }
      return this.#request().json();
    }
    arrayBuffer() { return this.#request().arrayBuffer(); }
    bytes() { return this.#request().bytes(); }
    blob() { return this.#request().blob(); }
    formData() { return this.#request().formData(); }
    clone() { return this.#request().clone(); }
  }
  const proto = VmRequest.prototype;
  Object.setPrototypeOf(proto, RequestCtor.prototype);
  const names = Object.getOwnPropertyNames(proto);
  for (let i = 0; i < names.length; i++) {
    const d = Object.getOwnPropertyDescriptor(proto, names[i]);
    if (names[i] === "constructor") d.value = RequestCtor; else d.enumerable = true;
    Object.defineProperty(proto, names[i], d);
  }
  if (vmEgress !== undefined) vmEgress([VmRequest.unwrap, textual], 2);

  // The method after the framing byte; the common ones as literals.
  function methodOf(raw, tab) {
    if (tab === 4 && raw.charCodeAt(1) === 71 && raw.charCodeAt(2) === 69 && raw.charCodeAt(3) === 84) return "GET";
    if (tab === 5 && raw.charCodeAt(1) === 80 && raw.charCodeAt(2) === 79 && raw.charCodeAt(3) === 83 &&
        raw.charCodeAt(4) === 84) return "POST";
    return raw.slice(1, tab);
  }

  function parseRequest(raw) {
    const c0 = raw.charCodeAt(0);
    if (c0 === 66) return makeBinaryRequest(raw);
    if (c0 === 76 || c0 === 69) {
      const tab = raw.indexOf("\t"), nl = raw.indexOf("\n");
      const method = methodOf(raw, tab), url = raw.slice(tab + 1, nl);
      if (c0 === 76 && lazyRequests) return new VmRequest(raw, method, url, nl + 1, -1);
      return makeRequest(url, method, raw, nl + 1, undefined);
    }
    // Legacy JSON framing: {"m":..,"u":..,"h":[[k,v]..]}\nBODY
    const nl = raw.indexOf("\n");
    const meta = JSON.parse(nl >= 0 ? raw.slice(0, nl) : raw);
    const bodyStr = nl >= 0 ? raw.slice(nl + 1) : "";
    const method = meta.m || "GET";
    const hdrIn = meta.h;
    if (method === "GET" && (!hdrIn || hdrIn.length === 0) && bodyStr.length === 0) {
      return new RequestCtor(meta.u);
    }
    const init = { method: method };
    if (hdrIn && hdrIn.length > 0) init.headers = hdrIn;
    if (bodyStr.length > 0 && method !== "GET" && method !== "HEAD") init.body = bodyStr;
    return new RequestCtor(meta.u, init);
  }

  // `drained`: whether this request's microtask checkpoint already ran.
  // Returns egress text, PENDING (text body still streaming in) or BYTES +
  // head (the body follows as `Uint8Array` chunks through op 103).
  function serialize(res, drained) {
    const eg = vmEgress === undefined ? undefined : vmEgress(res, 3);
    if (eg !== undefined) {
      const status = eg[0], list = eg[1], bodyOrFlag = eg[2];
      let head = status === 200 ? "200\n" : status + "\n";
      for (let i = 0; i < list.length; i += 2) {
        head += list[i] + "\t" + list[i + 1] + "\n";
      }
      if (typeof bodyOrFlag === "string") {
        if (!drained) drain();
        return head + "\n" + bodyOrFlag;
      }
      if (bodyOrFlag === null) {
        const body = res.body;
        if (!drained) drain();
        if (body === null) return head + "\n";
        stream = { reader: body.getReader(), p: undefined, watched: false };
        return BYTES + head;
      }
      const p = res.text();
      let st = promiseState(p);
      if (st !== 1) {
        performThen(p, undefined, undefined, undefined, undefined, undefined);
        drain();
        drained = true;
        st = promiseState(p);
        if (st === 0) { pendingText = { p: p, head: head }; return PENDING; }
      }
      if (!drained) drain();
      if (st === 2) throw promiseResult(p);
      return head + "\n" + promiseResult(p);
    }
    if (!(res instanceof ResponseCtor)) {
      const text = res === undefined || res === null ? "" : String(res);
      if (!drained) drain();
      return "200\ncontent-type\ttext/plain;charset=UTF-8\n\n" + text;
    }
    const status = res.status;
    let head = status + "\n", ct = null;
    res.headers.forEach(function(v, k) {
      head += k + "\t" + v + "\n";
      if (k === "content-type") ct = v;
    });
    if (status === 204 || status === 304) {
      if (!drained) drain();
      return head + "\n";
    }
    if (ct === null || !textual(ct)) {
      const body = res.body;
      if (!drained) drain();
      if (body === null) return head + "\n";
      stream = { reader: body.getReader(), p: undefined, watched: false };
      return BYTES + head;
    }
    const p = res.text();
    let st = promiseState(p);
    if (st !== 1) {
      performThen(p, undefined, undefined, undefined, undefined, undefined);
      drain();
      drained = true;
      st = promiseState(p);
      if (st === 0) { pendingText = { p: p, head: head }; return PENDING; }
    }
    if (!drained) drain();
    if (st === 2) throw promiseResult(p);
    return head + "\n" + promiseResult(p);
  }

  function handle(raw) {
    turn = null; pendingText = null;
    if (stream !== null) abandon();
    timerScope(0);
    let res = handler(parseRequest(raw));
    const then = (res !== null && (typeof res === "object" || typeof res === "function")) ? res.then : undefined;
    if (typeof then === "function") {
      if (then === PromiseThen && res instanceof PromiseCtor) {
        let st = promiseState(res);
        if (st === 1) {
          res = promiseResult(res);
          drain();
        } else {
          performThen(res, undefined, undefined, undefined, undefined, undefined);
          drain();
          st = promiseState(res);
          if (st === 1) {
            res = promiseResult(res);
          } else if (st === 2) {
            throw promiseResult(res);
          } else {
            const t = { val: undefined, err: undefined, settled: false, failed: false };
            performThen(
              res,
              function(v) { t.val = v; t.settled = true; },
              function(e) { t.err = e; t.failed = true; t.settled = true; },
              undefined, undefined, undefined
            );
            turn = t;
            return PENDING;
          }
        }
      } else {
        const t = { val: undefined, err: undefined, settled: false, failed: false };
        then.call(
          res,
          function(v) { t.val = v; t.settled = true; },
          function(e) { t.err = e; t.failed = true; t.settled = true; }
        );
        drain();
        if (!t.settled) { turn = t; return PENDING; }
        if (t.failed) throw t.err;
        res = t.val;
      }
      timerScope(2);
      return serialize(res, true);
    }
    timerScope(2);
    return serialize(res, false);
  }

  // `M` ingress: every request in order within this one turn, each with
  // the same result as its own `100` turn. Lengths are UTF-16 units (the
  // ingress is ASCII); each egress is followed by a `\n` so a lone surrogate
  // never pairs with the next reply's first unit.
  function batch(raw) {
    deferred = null;
    const n = raw.length;
    let pos = 1, done = 0, lens = "", out = "";
    while (pos + 7 <= n) {
      let len = 0;
      for (let k = 0; k < 7; k++) len = len * 10 + raw.charCodeAt(pos + k) - 48;
      pos += 7;
      const one = raw.slice(pos, pos + len);
      pos += len;
      let r;
      try {
        r = handle(one);
      } catch (e) {
        abandon();
        r = TEXT_500 + describe(e);
      }
      // Still in flight (PENDING, or a byte body): the host resumes it.
      if (r.charCodeAt(0) === 0) { deferred = r; break; }
      lens += done === 0 ? "" + r.length : "," + r.length;
      out += r + "\n";
      done++;
    }
    return "200\nx-offscript-batch\t" + done + (deferred === null ? ";" : "+;") + lens + "\n\n" + out;
  }

  // `C` ingress: the request a batch turn left in flight.
  function resume() {
    const d = deferred;
    deferred = null;
    if (d === null) return TEXT_500 + "no request in flight";
    return d === PENDING ? poll() : d;
  }

  // Op 101: one microtask checkpoint, then the pending response if settled.
  function poll(idle) {
    drain();
    const t = turn;
    if (t !== null) {
      if (!t.settled) { if (idle) timerScope(1); return PENDING; }
      timerScope(2);
      turn = null;
      if (t.failed) throw t.err;
      return serialize(t.val, true);
    }
    const pt = pendingText;
    if (pt !== null) {
      const st = promiseState(pt.p);
      if (st === 0) return PENDING;
      pendingText = null;
      if (st === 2) throw promiseResult(pt.p);
      return pt.head + "\n" + promiseResult(pt.p);
    }
    return TEXT_500 + "no pending response";
  }

  // Op 103: the next body chunk.
  function nextChunk() {
    const s = stream;
    if (s === null) return EOF;
    let p = s.p;
    if (p === undefined) { p = s.reader.read(); s.p = p; s.watched = false; }
    let st = promiseState(p);
    if (st === 0) {
      drain();
      st = promiseState(p);
      if (st === 0) {
        if (!s.watched) { s.watched = true; p.then(noop, noop); }
        return PENDING;
      }
    }
    s.p = undefined;
    if (st === 2) {
      if (!s.watched) p.then(noop, noop);
      stream = null;
      return FAIL + describe(promiseResult(p));
    }
    const r = promiseResult(p);
    if (r.done) { stream = null; return EOF; }
    return bytesOf(r.value);
  }

  const METHODS = [null, "GET", "POST", "PUT", "DELETE", "HEAD", "OPTIONS", "PATCH"];
  const TEXT_PLAIN_HDRS = ["content-type", "text/plain;charset=UTF-8"];

  // Zero-rope fast request parser for binary `\0FSQ` ingress (`op >= 0x01000000`):
  // bits 0..2 = method code, bit 3 = lazy, bit 4 = binary body, bit 5 = has headers,
  // bit 6 = has text body, bits 8..23 = ASCII URL length.
  function parseFastRequest(op, raw) {
    const mc = op & 7;
    const isLazy = (op & 8) !== 0;
    const isBin = (op & 16) !== 0;
    const hasHdrs = (op & 32) !== 0;
    const hasBody = (op & 64) !== 0;
    let method, url, hs;
    if (mc !== 0) {
      method = METHODS[mc];
      if (!hasHdrs && !hasBody && !isBin) {
        if (isLazy && lazyRequests) return new VmRequest(raw, method, raw, raw.length, raw.length);
        return method === "GET" ? new RequestCtor(raw) : new RequestCtor(raw, { method: method });
      }
      const ulen = (op >>> 8) & 65535;
      if (ulen !== 0 && ulen !== 65535) {
        url = raw.slice(0, ulen);
        hs = ulen + 1;
      } else {
        const nl = raw.indexOf("\n");
        url = nl < 0 ? raw : raw.slice(0, nl);
        hs = nl < 0 ? raw.length : nl + 1;
      }
    } else {
      const tab = raw.indexOf("\t"), nl = raw.indexOf("\n");
      method = raw.slice(1, tab);
      url = nl < 0 ? raw.slice(tab + 1) : raw.slice(tab + 1, nl);
      hs = nl < 0 ? raw.length : nl + 1;
    }
    if (isBin) {
      const body = ingressBody;
      ingressBody = null;
      const init = { method: method };
      if (hasHdrs) init.headers = buildHeaders(raw, hs, raw.length);
      if (body !== null && body.byteLength > 0 && method !== "GET" && method !== "HEAD") init.body = body;
      return new RequestCtor(url, init);
    }
    if (isLazy && lazyRequests) {
      const he = hasBody ? (hasHdrs ? -1 : hs) : raw.length;
      return new VmRequest(raw, method, url, hs, he);
    }
    if (!hasHdrs && !hasBody) {
      return method === "GET" ? new RequestCtor(url) : new RequestCtor(url, { method: method });
    }
    const he = hasBody ? (hasHdrs ? headerEnd(raw, hs) : hs) : raw.length;
    const init = { method: method };
    if (hasHdrs && he > hs) init.headers = buildHeaders(raw, hs, he);
    if (hasBody && he + 1 < raw.length && method !== "GET" && method !== "HEAD") {
      init.body = raw.slice(he + 1);
    }
    return new RequestCtor(url, init);
  }

  // Fast response serializer returning `[status, headersList, bodyStr]`,
  // `PENDING`, or `BYTES + head`. A shared output would pin the previous
  // headers and body graph until another request overwrote them.
  function serializeFast(res, drained) {
    const eg = vmEgress === undefined ? undefined : vmEgress(res, 3);
    if (eg !== undefined) {
      const status = eg[0], list = eg[1], bodyOrFlag = eg[2];
      if (typeof bodyOrFlag === "string") {
        if (!drained) drain();
        return [status, list, bodyOrFlag];
      }
      if (bodyOrFlag === null) {
        const body = res.body;
        if (!drained) drain();
        if (body === null) {
          return [status, list, ""];
        }
        let head = (status === 200 ? "200\n" : status + "\n");
        for (let i = 0; i < list.length; i += 2) head += list[i] + "\t" + list[i + 1] + "\n";
        stream = { reader: body.getReader(), p: undefined, watched: false };
        return BYTES + head;
      }
      const p = res.text();
      let st = promiseState(p);
      if (st !== 1) {
        performThen(p, undefined, undefined, undefined, undefined, undefined);
        drain();
        drained = true;
        st = promiseState(p);
        if (st === 0) { pendingText = { p: p, status: status, list: list, head: null }; return PENDING; }
      }
      if (!drained) drain();
      if (st === 2) throw promiseResult(p);
      return [status, list, promiseResult(p)];
    }
    if (!(res instanceof ResponseCtor)) {
      const text = res === undefined || res === null ? "" : String(res);
      if (!drained) drain();
      return [200, TEXT_PLAIN_HDRS, text];
    }
    const status = res.status, list = [];
    let ct = null;
    res.headers.forEach(function(v, k) {
      list.push(k, v);
      if (k === "content-type") ct = v;
    });
    if (status === 204 || status === 304) {
      if (!drained) drain();
      return [status, list, ""];
    }
    if (ct === null || !textual(ct)) {
      const body = res.body;
      if (!drained) drain();
      if (body === null) {
        return [status, list, ""];
      }
      let head = status + "\n";
      for (let i = 0; i < list.length; i += 2) head += list[i] + "\t" + list[i + 1] + "\n";
      stream = { reader: body.getReader(), p: undefined, watched: false };
      return BYTES + head;
    }
    const p = res.text();
    let st = promiseState(p);
    if (st !== 1) {
      performThen(p, undefined, undefined, undefined, undefined, undefined);
      drain();
      drained = true;
      st = promiseState(p);
      if (st === 0) { pendingText = { p: p, status: status, list: list, head: null }; return PENDING; }
    }
    if (!drained) drain();
    if (st === 2) throw promiseResult(p);
    return [status, list, promiseResult(p)];
  }

  function handleFast(op, raw) {
    turn = null; pendingText = null;
    if (stream !== null) abandon();
    timerScope(0);
    let res = handler(parseFastRequest(op, raw));
    const then = (res !== null && (typeof res === "object" || typeof res === "function")) ? res.then : undefined;
    if (typeof then === "function") {
      if (then === PromiseThen && res instanceof PromiseCtor) {
        let st = promiseState(res);
        if (st === 1) {
          res = promiseResult(res);
          drain();
        } else {
          performThen(res, undefined, undefined, undefined, undefined, undefined);
          drain();
          st = promiseState(res);
          if (st === 1) {
            res = promiseResult(res);
          } else if (st === 2) {
            throw promiseResult(res);
          } else {
            const t = { val: undefined, err: undefined, settled: false, failed: false };
            performThen(
              res,
              function(v) { t.val = v; t.settled = true; },
              function(e) { t.err = e; t.failed = true; t.settled = true; },
              undefined, undefined, undefined
            );
            turn = t;
            return PENDING;
          }
        }
      } else {
        const t = { val: undefined, err: undefined, settled: false, failed: false };
        then.call(
          res,
          function(v) { t.val = v; t.settled = true; },
          function(e) { t.err = e; t.failed = true; t.settled = true; }
        );
        drain();
        if (!t.settled) { turn = t; return PENDING; }
        if (t.failed) throw t.err;
        res = t.val;
      }
      timerScope(2);
      return serializeFast(res, true);
    }
    timerScope(2);
    return serializeFast(res, false);
  }

  // Op 111: poll a pending fast request into a response tuple, `PENDING`, or `BYTES + head`.
  function pollFast(idle) {
    drain();
    const t = turn;
    if (t !== null) {
      if (!t.settled) { if (idle) timerScope(1); return PENDING; }
      timerScope(2);
      turn = null;
      if (t.failed) throw t.err;
      return serializeFast(t.val, true);
    }
    const pt = pendingText;
    if (pt !== null) {
      const st = promiseState(pt.p);
      if (st === 0) return PENDING;
      pendingText = null;
      if (st === 2) throw promiseResult(pt.p);
      return [pt.status, pt.list, promiseResult(pt.p)];
    }
    return [500, TEXT_PLAIN_HDRS, "no pending response"];
  }

  // Direct-to-Slot-4 text serializer for `batchFast`: avoids `Uint8Array`
  // byte-by-byte JS writes and avoids `NumberToString` on 200 OK.
  function serializeFastText(res, drained) {
    const eg = vmEgress === undefined ? undefined : vmEgress(res, 3);
    if (eg !== undefined) {
      const status = eg[0], list = eg[1], bodyOrFlag = eg[2];
      const hlen = list.length;
      let head;
      if (status === 200) {
        if (hlen === 2 && list[0] === "content-type") {
          const v0 = list[1];
          if (v0 === "text/plain;charset=UTF-8") head = "200\ncontent-type\ttext/plain;charset=UTF-8\n";
          else if (v0 === "application/json") head = "200\ncontent-type\tapplication/json\n";
          else if (v0 === "text/html; charset=UTF-8") head = "200\ncontent-type\ttext/html; charset=UTF-8\n";
          else head = "200\ncontent-type\t" + v0 + "\n";
        } else if (hlen === 4 && list[0] === "content-type") {
          const v0 = list[1];
          if (v0 === "text/plain;charset=UTF-8") head = "200\ncontent-type\ttext/plain;charset=UTF-8\n" + list[2] + "\t" + list[3] + "\n";
          else if (v0 === "application/json") head = "200\ncontent-type\tapplication/json\n" + list[2] + "\t" + list[3] + "\n";
          else if (v0 === "text/html; charset=UTF-8") head = "200\ncontent-type\ttext/html; charset=UTF-8\n" + list[2] + "\t" + list[3] + "\n";
          else head = "200\ncontent-type\t" + v0 + "\n" + list[2] + "\t" + list[3] + "\n";
        } else if (hlen === 0) {
          head = "200\n";
        } else {
          head = "200\n";
          for (let i = 0; i < hlen; i += 2) head += list[i] + "\t" + list[i + 1] + "\n";
        }
      } else {
        head = status + "\n";
        for (let i = 0; i < hlen; i += 2) head += list[i] + "\t" + list[i + 1] + "\n";
      }
      if (typeof bodyOrFlag === "string") {
        if (!drained) drain();
        return head + "\n" + bodyOrFlag;
      }
      if (bodyOrFlag === null) {
        const body = res.body;
        if (!drained) drain();
        if (body === null) return head + "\n";
        stream = { reader: body.getReader(), p: undefined, watched: false };
        return BYTES + head;
      }
      const p = res.text();
      let st = promiseState(p);
      if (st !== 1) {
        performThen(p, undefined, undefined, undefined, undefined, undefined);
        drain();
        drained = true;
        st = promiseState(p);
        if (st === 0) { pendingText = { p: p, status: status, list: list, head: head }; return PENDING; }
      }
      if (!drained) drain();
      if (st === 2) throw promiseResult(p);
      return head + "\n" + promiseResult(p);
    }
    if (!(res instanceof ResponseCtor)) {
      const text = res === undefined || res === null ? "" : String(res);
      if (!drained) drain();
      return "200\ncontent-type\ttext/plain;charset=UTF-8\n\n" + text;
    }
    const status = res.status, list = [];
    let head = status === 200 ? "200\n" : status + "\n", ct = null;
    res.headers.forEach(function(v, k) {
      list.push(k, v);
      if (k === "content-type") ct = v;
      head += k + "\t" + v + "\n";
    });
    if (status === 204 || status === 304) {
      if (!drained) drain();
      return head + "\n";
    }
    if (ct === null || !textual(ct)) {
      const body = res.body;
      if (!drained) drain();
      if (body === null) return head + "\n";
      stream = { reader: body.getReader(), p: undefined, watched: false };
      return BYTES + head;
    }
    const p = res.text();
    let st = promiseState(p);
    if (st !== 1) {
      performThen(p, undefined, undefined, undefined, undefined, undefined);
      drain();
      drained = true;
      st = promiseState(p);
      if (st === 0) { pendingText = { p: p, status: status, list: list, head: head }; return PENDING; }
    }
    if (!drained) drain();
    if (st === 2) throw promiseResult(p);
    return head + "\n" + promiseResult(p);
  }

  function handleFastText(op, raw) {
    turn = null; pendingText = null;
    if (stream !== null) abandon();
    timerScope(0);
    let res = handler(parseFastRequest(op, raw));
    const then = (res !== null && (typeof res === "object" || typeof res === "function")) ? res.then : undefined;
    if (typeof then === "function") {
      if (then === PromiseThen && res instanceof PromiseCtor) {
        let st = promiseState(res);
        if (st === 1) {
          res = promiseResult(res);
          drain();
        } else {
          performThen(res, undefined, undefined, undefined, undefined, undefined);
          drain();
          st = promiseState(res);
          if (st === 1) {
            res = promiseResult(res);
          } else if (st === 2) {
            throw promiseResult(res);
          } else {
            const t = { val: undefined, err: undefined, settled: false, failed: false };
            performThen(
              res,
              function(v) { t.val = v; t.settled = true; },
              function(e) { t.err = e; t.failed = true; t.settled = true; },
              undefined, undefined, undefined
            );
            turn = t;
            return PENDING;
          }
        }
      } else {
        const t = { val: undefined, err: undefined, settled: false, failed: false };
        then.call(
          res,
          function(v) { t.val = v; t.settled = true; },
          function(e) { t.err = e; t.failed = true; t.settled = true; }
        );
        drain();
        if (!t.settled) { turn = t; return PENDING; }
        if (t.failed) throw t.err;
        res = t.val;
      }
      timerScope(2);
      return serializeFastText(res, true);
    }
    timerScope(2);
    return serializeFastText(res, false);
  }

  // Op 112: run a 1..=32 ASCII request batch in a single Wasm call, returning
  // one `FSB2;` string that the guest bridge copies straight into Slot 4 with
  // ONE `with_i8_range` (zero per-request reflection, zero `Uint8Array` loops,
  // zero `HC_HTTP_STREAM_CHUNK` exits, zero retained JS scratch buffers).
  function batchFast(raw) {
    deferredFast = null;
    const count = raw.charCodeAt(1);
    let tbl = 2;
    let inPos = 2 + count * 8;
    if (count === 1) {
      const rf = raw.charCodeAt(tbl);
      const mc = raw.charCodeAt(tbl + 1);
      const ulen = raw.charCodeAt(tbl + 2) | (raw.charCodeAt(tbl + 3) << 7) | (raw.charCodeAt(tbl + 4) << 14);
      const tlen = raw.charCodeAt(tbl + 5) | (raw.charCodeAt(tbl + 6) << 7) | (raw.charCodeAt(tbl + 7) << 14);
      const rec = raw.slice(inPos, inPos + tlen);
      const op = 16777216 | (mc & 7) | ((rf & 15) << 3) | ((ulen & 65535) << 8);
      let r;
      try { r = handleFastText(op, rec); } catch (e) { abandon(); r = TEXT_500 + describe(e); }
      if (r.charCodeAt(0) === 0) return r;
      return "FSB2;1;\n" + r;
    }
    let done = 0, lens = "", out = "", approx = 0;
    for (let i = 0; i < count; i++) {
      const rf = raw.charCodeAt(tbl);
      const mc = raw.charCodeAt(tbl + 1);
      const ulen = raw.charCodeAt(tbl + 2) | (raw.charCodeAt(tbl + 3) << 7) | (raw.charCodeAt(tbl + 4) << 14);
      const tlen = raw.charCodeAt(tbl + 5) | (raw.charCodeAt(tbl + 6) << 7) | (raw.charCodeAt(tbl + 7) << 14);
      tbl += 8;
      const rec = raw.slice(inPos, inPos + tlen);
      inPos += tlen;
      const op = 16777216 | (mc & 7) | ((rf & 15) << 3) | ((ulen & 65535) << 8);
      let r;
      try {
        r = handleFastText(op, rec);
      } catch (e) {
        abandon();
        r = TEXT_500 + describe(e);
      }
      if (r.charCodeAt(0) === 0) {
        deferredFast = r;
        break;
      }
      // Keep the Slot 4 batch within the 2 MiB worst-case UTF-8 budget.
      if (done > 0 && approx + r.length > 600000) {
        deferredFast = r;
        break;
      }
      approx += r.length;
      lens += done === 0 ? "" + r.length : "," + r.length;
      out += r + "\n";
      done++;
    }
    return "FSB2;" + done + (deferredFast === null ? ";" : "+;") + lens + "\n" + out;
  }

  __es.module_host = function(op, arg) {
    if (op === 112) {
      try { return batchFast(arg); } catch (e) {
        abandon();
        return "FSB2;1;\n" + TEXT_500 + describe(e);
      }
    }
    if (op === 113) {
      try {
        const d = deferredFast;
        deferredFast = null;
        if (d === null) return "FSB2;1;\n" + TEXT_500 + "no pending response";
        if (d === PENDING) return pollFast();
        if (d.charCodeAt(0) === 0) return d;
        return "FSB2;1;\n" + d;
      } catch (e) {
        abandon();
        return "FSB2;1;\n" + TEXT_500 + describe(e);
      }
    }
    if (op >= 16777216) {
      try { return handleFast(op, arg); } catch (e) {
        abandon();
        return [500, TEXT_PLAIN_HDRS, describe(e)];
      }
    }
    if (op === 111) {
      try { return pollFast(arg === ""); } catch (e) {
        abandon();
        return [500, TEXT_PLAIN_HDRS, describe(e)];
      }
    }
    if (op === 103) {
      try { return nextChunk(); } catch (e) { abandon(); return FAIL + describe(e); }
    }
    if (op === 102) { ingressBody = arg; return null; }
    if (op === 104) { abandon(); ingressBody = null; return null; }
    try {
      if (op === 101) return poll(arg === "");
      const c0 = arg.charCodeAt(0);
      return c0 === 77 ? batch(arg) : c0 === 67 ? resume() : handle(arg);
    } catch (e) {
      abandon();
      return TEXT_500 + describe(e);
    }
  };

  // Initialize Fetch/URL/Headers state during `$init` so the `L1` template
  // carries it (no per-request first-use initialization after resets).
  try {
    const wr = new RequestCtor("http://localhost/__offscript_vm_warm?k=v", {
      method: "POST", headers: [["x-warm", "1"]], body: "w"
    });
    new URL(wr.url).searchParams.get("k");
    wr.headers.get("x-warm");
    wr.text().then(noop, noop);
    const w = "LGET\thttp://localhost/\nx-warm\t1\n\n";
    const lazy = new VmRequest(w, "GET", "http://localhost/", w.indexOf("\n") + 1, -1);
    lazy.headers.get("x-warm");
    lazy.signal;
    const wj = "LPOST\thttp://localhost/\n\n{\"w\":1}";
    const lazyJ = new VmRequest(wj, "POST", "http://localhost/", wj.indexOf("\n") + 1, -1);
    lazyJ.json().then(noop, noop);
    serialize(ResponseCtor.json({ warm: true }, { headers: { "x-warm": "1" } }), true);
    serialize(new ResponseCtor("w", { status: 200, headers: { "x-warm": "1" } }), false);
    serializeFast(ResponseCtor.json({ warm: true }, { headers: { "x-warm": "1" } }), true);
    serializeFast(new ResponseCtor("w", { status: 200, headers: { "x-warm": "1" } }), false);
    const wRes = new ResponseCtor("w", { status: 200, headers: { "Content-Type": "text/html; charset=UTF-8" } });
    const wRes2 = new ResponseCtor(wRes.body, wRes);
    wRes2.headers.set("x-warm", "1");
    new ResponseCtor("w", { headers: wRes2.headers });
    serializeFastText(wRes2, true);
    // Byte-body path: ArrayBuffer bodies, `res.body` readers and chunk reads.
    const wb = new RequestCtor("http://localhost/", { method: "POST", body: new AB(1) });
    wb.arrayBuffer().then(noop, noop);
    if (serialize(new ResponseCtor(new U8(1)), true) === BYTES + "200\n") {
      nextChunk(); nextChunk();
    }
    abandon();
    drain();
  } catch (e) {}
  abandon();
})();
"#;

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HandlerKind {
    Script,
    Http,
    Raw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    Native,
    Js,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheManifest {
    pub format_version: u32,
    pub runtime_id: String,
    pub elf_sha256: String,
    pub runtime_cwasm_sha256: String,
    pub regex_cwasm_sha256: String,
    pub slot0_sha256: String,
    pub l0_sha256: String,
    pub slot3_size_bytes: usize,
    pub gc_heap_initial_bytes: u64,
    pub l0_pages: usize,
    pub runtime_wasm_bytes: usize,
    pub runtime_cwasm_bytes: usize,
    pub regex_cwasm_bytes: usize,
    pub l0_snap_bytes: usize,
}

#[derive(Debug, Clone, Default)]
pub struct PrewarmOptions {
    pub cache_dir: Option<PathBuf>,
    pub unikernel_elf: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct PrewarmReport {
    pub cache_dir: PathBuf,
    pub elf_path: PathBuf,
    pub runtime_id: String,
    pub elf_bytes: usize,
    pub runtime_wasm_bytes: usize,
    pub runtime_cwasm_bytes: usize,
    pub regex_cwasm_bytes: usize,
    pub l0_snap_bytes: usize,
    pub l0_pages: usize,
    pub build_runtime_ms: f64,
    pub precompile_ms: f64,
    pub capture_l0_ms: f64,
    pub total_ms: f64,
    pub reused_cache: bool,
}

pub struct LoadedL0Cache {
    pub cache_dir: PathBuf,
    pub manifest: CacheManifest,
    pub kernel: Arc<UnikernelImage>,
    pub l0_layer: SnapshotLayer,
    pub l0_sha256: [u8; 32],
    pub l0_template: Arc<MaterializedSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UksnapMetadata {
    pub format_version: u32,
    pub entry_name: String,
    pub handler_kind: HandlerKind,
    pub request_loop: bool,
    pub runtime_id: String,
    pub slot0_sha256: String,
    pub slot1_sha256: String,
    pub l0_sha256: String,
    pub slot3_size_bytes: usize,
    pub gc_heap_initial_bytes: u64,
    pub l1_pages: usize,
    pub init_console: String,
}

pub struct UksnapBundle {
    pub meta: UksnapMetadata,
    pub unit_cwasm: Vec<u8>,
    pub l1_layer: SnapshotLayer,
}

#[derive(Debug, Clone)]
pub struct SnapshotOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub mode_js: bool,
    pub force_http: bool,
    pub cache_dir: Option<PathBuf>,
    pub unikernel_elf: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct SnapshotReport {
    pub output: PathBuf,
    pub bundle_bytes: usize,
    pub unit_cwasm_bytes: usize,
    pub l1_snap_bytes: usize,
    pub l1_pages: usize,
    pub handler_kind: HandlerKind,
    pub compile_ms: f64,
    pub precompile_ms: f64,
    pub checkpoint_ms: f64,
    pub total_ms: f64,
}

#[derive(Debug, Clone, Default)]
pub struct VmRunOptions {
    pub input: PathBuf,
    pub mode: Option<RunMode>,
    pub node_compat: bool,
    pub dir_mounts: Vec<(String, PathBuf)>,
    pub env: Vec<(String, String)>,
    pub args: Vec<String>,
    pub export: Option<String>,
    pub vm_stats: bool,
    pub request: Option<String>,
    pub cache_dir: Option<PathBuf>,
    pub unikernel_elf: Option<PathBuf>,
    pub tiered: bool,
    pub tier_threshold: Option<u32>,
    pub lazy: bool,
    pub eval_tier0: Option<bool>,
    pub module: bool,
}

#[derive(Debug, Clone)]
pub struct VmRunResult {
    pub stdout: String,
    pub kind: &'static str,
    pub setup_us: u64,
    pub kvm_run_us: u64,
    pub dirty_kib: usize,
    pub demand_pfs: u32,
    pub exits: u32,
    pub trap_count: u32,
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// 256 bits straight from the operating system's generator for a restore or
/// reset (see [`offscript_unikernel_vmm::fresh_rng_seed`]).
pub(crate) fn fresh_rng_seed() -> [u64; 4] {
    offscript_unikernel_vmm::fresh_rng_seed()
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("artifact");
    let tmp_path = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
    let write_res = (|| -> Result<()> {
        let mut f = fs::File::create(&tmp_path)
            .with_context(|| format!("creating temp file {}", tmp_path.display()))?;
        f.write_all(bytes)
            .with_context(|| format!("writing {}", tmp_path.display()))?;
        f.flush()
            .with_context(|| format!("flushing {}", tmp_path.display()))?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e)
            .with_context(|| format!("renaming {} -> {}", tmp_path.display(), path.display()));
    }
    Ok(())
}

/// Resolve the default unikernel artifact cache directory:
/// `$OFFSCRIPT_CACHE_DIR/unikernel`, `$XDG_CACHE_HOME/offscript/unikernel`,
/// or `~/.cache/offscript/unikernel`.
pub fn resolve_cache_dir(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(dir) = explicit {
        return Ok(dir.to_path_buf());
    }
    if let Some(dir) = std::env::var_os("OFFSCRIPT_CACHE_DIR").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir).join("unikernel"));
    }
    if let Some(dir) = std::env::var_os("XDG_CACHE_HOME").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir).join("offscript").join("unikernel"));
    }
    let home = std::env::var_os("HOME").context("HOME is not set; pass --cache-dir")?;
    Ok(PathBuf::from(home).join(".cache/offscript/unikernel"))
}

/// Locate the built Ring-0 `offscript-unikernel` ELF binary.
pub fn find_unikernel_elf(
    explicit: Option<&Path>,
    cache_dir: Option<&Path>,
) -> Result<PathBuf> {
    if let Some(path) = explicit {
        ensure!(
            path.is_file(),
            "unikernel ELF not found at {}",
            path.display()
        );
        return Ok(path.to_path_buf());
    }
    if let Some(env_path) = std::env::var_os("OFFSCRIPT_UNIKERNEL_ELF").filter(|p| !p.is_empty()) {
        let p = PathBuf::from(env_path);
        ensure!(
            p.is_file(),
            "$OFFSCRIPT_UNIKERNEL_ELF points to missing file {}",
            p.display()
        );
        return Ok(p);
    }

    let mut candidates = Vec::new();
    // 1. Sibling of current executable (e.g. target/<profile>/offscript -> target/x86_64-unknown-none/{release,test262}/offscript-unikernel)
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("offscript-unikernel"));
            if let Some(target_dir) = exe_dir.parent() {
                candidates.push(target_dir.join("x86_64-unknown-none/release/offscript-unikernel"));
                candidates.push(target_dir.join("x86_64-unknown-none/test262/offscript-unikernel"));
            }
            if let Some(repo_dir) = exe_dir.parent().and_then(|p| p.parent()) {
                candidates.push(repo_dir.join("target/x86_64-unknown-none/release/offscript-unikernel"));
                candidates.push(repo_dir.join("target/x86_64-unknown-none/test262/offscript-unikernel"));
            }
        }
    }
    // 2. Relative to current working directory
    candidates.push(PathBuf::from(
        "target/x86_64-unknown-none/release/offscript-unikernel",
    ));
    candidates.push(PathBuf::from(
        "target/x86_64-unknown-none/test262/offscript-unikernel",
    ));
    // 3. Only use a cached guest from the same native artifact format.
    if let Some(dir) = cache_dir.filter(|dir| shared_version_matches(dir)) {
        candidates.push(dir.join("offscript-unikernel"));
    }
    // 4. Build-time manifest directory (handy for unit tests invoked from another cwd)
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest_dir.join("target/x86_64-unknown-none/release/offscript-unikernel"));
    candidates.push(manifest_dir.join("target/x86_64-unknown-none/test262/offscript-unikernel"));

    for candidate in &candidates {
        if candidate.is_file() {
            return Ok(candidate.clone());
        }
    }
    bail!(
        "could not locate offscript-unikernel ELF; pass --unikernel-elf PATH, set \
         OFFSCRIPT_UNIKERNEL_ELF, or build crates/unikernel for x86_64-unknown-none"
    )
}

/// Run a closure on a 16 MiB stack thread (required by `units::runtime` / `Runtime::build`).
pub(crate) fn on_large_stack<T: Send>(f: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("offscript-vm-compile".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, f)?
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

pub(crate) fn current_script_runtime_id_for(node_compat: bool) -> Result<String> {
    on_large_stack(move || {
        let rt = crate::units::runtime_metadata(
            crate::units::Variant::Script,
            crate::JavascriptOptions {
                node_compat,
                ..Default::default()
            },
        )?;
        Ok(rt.manifest.id.clone())
    })
}

fn current_script_runtime_id() -> Result<String> {
    current_script_runtime_id_for(false)
}

fn build_script_runtime_wasm_for(node_compat: bool) -> Result<(String, Vec<u8>)> {
    on_large_stack(move || {
        let rt = crate::units::runtime(
            crate::units::Variant::Script,
            crate::JavascriptOptions {
                node_compat,
                ..Default::default()
            },
        )?;
        Ok((rt.manifest.id.clone(), rt.wasm.clone()))
    })
}

fn read_cache_manifest(cache_dir: &Path) -> Option<CacheManifest> {
    let bytes = fs::read(cache_dir.join("manifest.json")).ok()?;
    let manifest: CacheManifest = serde_json::from_slice(&bytes).ok()?;
    if manifest.format_version != CACHE_FORMAT_VERSION {
        return None;
    }
    Some(manifest)
}

// A variant can have no manifest yet, and the engines-only path never
// loads one. Check the shared files separately before reusing native code.
fn shared_version_matches(base_dir: &Path) -> bool {
    let mut version = [0; 4];
    fs::File::open(base_dir.join(SHARED_ENGINE_VERSION))
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut version))
        .is_ok() && u32::from_le_bytes(version) == CACHE_FORMAT_VERSION
}

fn shared_engines_exist(base_dir: &Path) -> bool {
    shared_version_matches(base_dir)
        && base_dir.join("regex_engine.cwasm").is_file()
        && base_dir.join("normalizer.cwasm").is_file()
        && base_dir.join("temporal.cwasm").is_file()
        && base_dir.join("intl.cwasm").is_file()
        && base_dir.join("tzif.bin").is_file()
}

fn variant_cache_dir(base_dir: &Path, node_compat: bool) -> PathBuf {
    if node_compat {
        base_dir.join("node-compat")
    } else {
        base_dir.to_path_buf()
    }
}

fn cache_artifacts_exist(base_dir: &Path, node_compat: bool) -> bool {
    let vdir = variant_cache_dir(base_dir, node_compat);
    vdir.join("manifest.json").is_file()
        && base_dir.join("offscript-unikernel").is_file()
        && vdir.join("runtime.cwasm").is_file()
        && shared_engines_exist(base_dir)
        && vdir.join("es2025-base.snap").is_file()
}

/// Prewarm Slot 0 (`runtime.cwasm`, `regex_engine.cwasm`, `normalizer.cwasm`,
/// `temporal.cwasm`, `intl.cwasm`, `FSI1` ICU4X Intl data, `FSTZ1` IANA TZif pack)
/// and the `L0` generic ES2025+ base snapshot (`es2025-base.snap`) atomically.
pub fn prewarm(opts: &PrewarmOptions, force: bool) -> Result<PrewarmReport> {
    prewarm_variant(opts, force, false)
}

pub fn prewarm_variant(
    opts: &PrewarmOptions,
    force: bool,
    node_compat: bool,
) -> Result<PrewarmReport> {
    let t_total = Instant::now();
    let base_dir = resolve_cache_dir(opts.cache_dir.as_deref())?;
    let vdir = variant_cache_dir(&base_dir, node_compat);
    let elf_path = find_unikernel_elf(opts.unikernel_elf.as_deref(), Some(&base_dir))?;
    let elf_bytes = fs::read(&elf_path)
        .with_context(|| format!("reading unikernel ELF {}", elf_path.display()))?;
    let elf_sha = hex_encode(&sha256_bytes(&elf_bytes));

    if !force && cache_artifacts_exist(&base_dir, node_compat) {
        if let Some(manifest) = read_cache_manifest(&vdir) {
            let rt_id = current_script_runtime_id_for(node_compat)?;
            if manifest.elf_sha256 == elf_sha && manifest.runtime_id == rt_id {
                return Ok(PrewarmReport {
                    cache_dir: vdir,
                    elf_path,
                    runtime_id: manifest.runtime_id,
                    elf_bytes: elf_bytes.len(),
                    runtime_wasm_bytes: manifest.runtime_wasm_bytes,
                    runtime_cwasm_bytes: manifest.runtime_cwasm_bytes,
                    regex_cwasm_bytes: manifest.regex_cwasm_bytes,
                    l0_snap_bytes: manifest.l0_snap_bytes,
                    l0_pages: manifest.l0_pages,
                    build_runtime_ms: 0.0,
                    precompile_ms: 0.0,
                    capture_l0_ms: 0.0,
                    total_ms: t_total.elapsed().as_secs_f64() * 1000.0,
                    reused_cache: true,
                });
            }
        }
    }

    let t_rt = Instant::now();
    let (runtime_id, runtime_wasm) = build_script_runtime_wasm_for(node_compat)?;
    let build_runtime_ms = t_rt.elapsed().as_secs_f64() * 1000.0;

    let t_pre = Instant::now();
    let reuse_shared = !force && shared_engines_exist(&base_dir);
    let (runtime_cwasm, regex_cwasm, norm_cwasm, temporal_cwasm, intl_cwasm, tz_data) =
        if reuse_shared {
            let runtime_cwasm = precompile_for_unikernel(&runtime_wasm, DEFAULT_GC_HEAP_BYTES)
                .context("precompiling runtime.cwasm for unikernel")?;
            let regex_cwasm = fs::read(base_dir.join("regex_engine.cwasm"))?;
            let norm_cwasm = fs::read(base_dir.join("normalizer.cwasm"))?;
            let temporal_cwasm = fs::read(base_dir.join("temporal.cwasm"))?;
            let intl_cwasm = fs::read(base_dir.join("intl.cwasm"))?;
            let tz_data = fs::read(base_dir.join("tzif.bin"))?;
            (
                runtime_cwasm,
                regex_cwasm,
                norm_cwasm,
                temporal_cwasm,
                intl_cwasm,
                tz_data,
            )
        } else {
            let regex_wasm = crate::regex_engine::REGEX.module();
            let norm_wasm = crate::regex_engine::NORMALIZER.module();
            let temporal_wasm = crate::regex_engine::TEMPORAL.module();
            let intl_wasm = crate::regex_engine::INTL.module();
            let (rt, re, no, te, inl) = std::thread::scope(
                |s| -> Result<(Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>)> {
                    let rt_handle = s.spawn(|| {
                        precompile_for_unikernel(&runtime_wasm, DEFAULT_GC_HEAP_BYTES)
                            .context("precompiling runtime.cwasm for unikernel")
                    });
                    let intl_handle = s.spawn(|| {
                        precompile_aux_for_unikernel(intl_wasm, DEFAULT_GC_HEAP_BYTES)
                            .context("precompiling intl.cwasm for unikernel")
                    });
                    let temporal_handle = s.spawn(|| {
                        precompile_aux_for_unikernel(temporal_wasm, DEFAULT_GC_HEAP_BYTES)
                            .context("precompiling temporal.cwasm for unikernel")
                    });
                    let regex_cwasm =
                        precompile_aux_for_unikernel(regex_wasm, DEFAULT_GC_HEAP_BYTES)
                            .context("precompiling regex_engine.cwasm for unikernel")?;
                    let norm_cwasm =
                        precompile_aux_for_unikernel(norm_wasm, DEFAULT_GC_HEAP_BYTES)
                            .context("precompiling normalizer.cwasm for unikernel")?;
                    let temporal_cwasm = temporal_handle
                        .join()
                        .unwrap_or_else(|p| std::panic::resume_unwind(p))?;
                    let intl_cwasm = intl_handle
                        .join()
                        .unwrap_or_else(|p| std::panic::resume_unwind(p))?;
                    let runtime_cwasm = rt_handle
                        .join()
                        .unwrap_or_else(|p| std::panic::resume_unwind(p))?;
                    Ok((
                        runtime_cwasm,
                        regex_cwasm,
                        norm_cwasm,
                        temporal_cwasm,
                        intl_cwasm,
                    ))
                },
            )?;
            let tz_data = pack_default_tzif_blob().unwrap_or_default();
            (rt, re, no, te, inl, tz_data)
        };
    let intl_data = default_intl_data_blob_ref();
    let precompile_ms = t_pre.elapsed().as_secs_f64() * 1000.0;

    let t_l0 = Instant::now();
    let kernel = UnikernelImage::load_elf_with_capabilities(
        &elf_bytes,
        Some(&runtime_cwasm),
        [
            Some(&regex_cwasm),
            Some(&norm_cwasm),
            Some(&temporal_cwasm),
            Some(&intl_cwasm),
        ],
        (!intl_data.is_empty()).then_some(intl_data),
        (!tz_data.is_empty()).then_some(tz_data.as_slice()),
        HOST_CAP_ALL,
    )
    .context("packing Slot 0 unikernel + runtime.cwasm + lazy engines + FSI1/FSTZ1")?;
    let slot0_sha = hex_encode(&kernel.slot0_sha256);

    let kvm = offscript_unikernel_vmm::ring_backend::open_kvm().context("opening /dev/kvm for L0 snapshot capture")?;
    let l0_layer = WarmVm::capture_l0_base(
        &kvm,
        &kernel,
        DEFAULT_SLOT3_SIZE,
        DEFAULT_GC_HEAP_BYTES,
    )
    .context("capturing L0 base snapshot")?;
    let l0_bytes_zstd = l0_layer
        .to_bytes(true)
        .context("compressing L0 snapshot with zstd")?;
    let l0_sha = hex_encode(&sha256_bytes(&l0_bytes_zstd));
    let capture_l0_ms = t_l0.elapsed().as_secs_f64() * 1000.0;

    // Atomically publish shared engines into base_dir and variant runtime/L0 into vdir.
    fs::create_dir_all(&base_dir)
        .with_context(|| format!("creating cache dir {}", base_dir.display()))?;
    fs::create_dir_all(&vdir)
        .with_context(|| format!("creating variant cache dir {}", vdir.display()))?;
    write_atomic(&base_dir.join("offscript-unikernel"), &elf_bytes)?;
    if !reuse_shared {
        write_atomic(&base_dir.join("regex_engine.cwasm"), &regex_cwasm)?;
        write_atomic(&base_dir.join("normalizer.cwasm"), &norm_cwasm)?;
        write_atomic(&base_dir.join("temporal.cwasm"), &temporal_cwasm)?;
        write_atomic(&base_dir.join("intl.cwasm"), &intl_cwasm)?;
        write_atomic(&base_dir.join("tzif.bin"), &tz_data)?;
        write_atomic(&base_dir.join(SHARED_ENGINE_VERSION), &CACHE_FORMAT_VERSION.to_le_bytes())?;
    }
    write_atomic(&vdir.join("runtime.cwasm"), &runtime_cwasm)?;
    write_atomic(&vdir.join("es2025-base.snap"), &l0_bytes_zstd)?;

    let manifest = CacheManifest {
        format_version: CACHE_FORMAT_VERSION,
        runtime_id: runtime_id.clone(),
        elf_sha256: elf_sha,
        runtime_cwasm_sha256: hex_encode(&sha256_bytes(&runtime_cwasm)),
        regex_cwasm_sha256: hex_encode(&sha256_bytes(&regex_cwasm)),
        slot0_sha256: slot0_sha,
        l0_sha256: l0_sha,
        slot3_size_bytes: DEFAULT_SLOT3_SIZE,
        gc_heap_initial_bytes: DEFAULT_GC_HEAP_BYTES,
        l0_pages: l0_layer.pages.len(),
        runtime_wasm_bytes: runtime_wasm.len(),
        runtime_cwasm_bytes: runtime_cwasm.len(),
        regex_cwasm_bytes: regex_cwasm.len(),
        l0_snap_bytes: l0_bytes_zstd.len(),
    };
    let manifest_json = serde_json::to_vec_pretty(&manifest)?;
    write_atomic(&vdir.join("manifest.json"), &manifest_json)?;

    Ok(PrewarmReport {
        cache_dir: vdir,
        elf_path,
        runtime_id,
        elf_bytes: elf_bytes.len(),
        runtime_wasm_bytes: runtime_wasm.len(),
        runtime_cwasm_bytes: runtime_cwasm.len(),
        regex_cwasm_bytes: regex_cwasm.len(),
        l0_snap_bytes: l0_bytes_zstd.len(),
        l0_pages: l0_layer.pages.len(),
        build_runtime_ms,
        precompile_ms,
        capture_l0_ms,
        total_ms: t_total.elapsed().as_secs_f64() * 1000.0,
        reused_cache: false,
    })
}

/// Load the cached `L0` runtime + `memfd` CoW template, auto-prewarming if missing or stale.
pub fn load_or_prewarm(
    opts: &PrewarmOptions,
    require_runtime_id: Option<&str>,
) -> Result<LoadedL0Cache> {
    load_or_prewarm_variant(opts, require_runtime_id, false)
}

pub fn load_or_prewarm_variant(
    opts: &PrewarmOptions,
    require_runtime_id: Option<&str>,
    node_compat: bool,
) -> Result<LoadedL0Cache> {
    let base_dir = resolve_cache_dir(opts.cache_dir.as_deref())?;
    let vdir = variant_cache_dir(&base_dir, node_compat);
    let need_prewarm = if !cache_artifacts_exist(&base_dir, node_compat) {
        true
    } else if let Some(manifest) = read_cache_manifest(&vdir) {
        if let Some(req_rt) = require_runtime_id {
            manifest.runtime_id != req_rt
        } else {
            false
        }
    } else {
        true
    };

    if need_prewarm {
        let rep = prewarm_variant(opts, false, node_compat)?;
        if !rep.reused_cache {
            eprintln!(
                "Prewarmed L0 cache{} in {} ({:.1} ms; runtime.cwasm={} KiB, L0={} KiB zstd)",
                if node_compat { " (--node-compat)" } else { "" },
                rep.cache_dir.display(),
                rep.total_ms,
                rep.runtime_cwasm_bytes / 1024,
                rep.l0_snap_bytes / 1024,
            );
        }
    }

    let manifest = read_cache_manifest(&vdir)
        .with_context(|| format!("reading cache manifest in {}", vdir.display()))?;
    let elf_bytes = fs::read(base_dir.join("offscript-unikernel"))
        .context("reading cached offscript-unikernel")?;
    let runtime_cwasm =
        fs::read(vdir.join("runtime.cwasm")).context("reading cached runtime.cwasm")?;
    let regex_cwasm = fs::read(base_dir.join("regex_engine.cwasm"))
        .context("reading cached regex_engine.cwasm")?;
    let norm_cwasm = fs::read(base_dir.join("normalizer.cwasm"))
        .context("reading cached normalizer.cwasm")?;
    let temporal_cwasm = fs::read(base_dir.join("temporal.cwasm"))
        .context("reading cached temporal.cwasm")?;
    let intl_cwasm = fs::read(base_dir.join("intl.cwasm"))
        .context("reading cached intl.cwasm")?;
    let tz_data = fs::read(base_dir.join("tzif.bin")).context("reading cached tzif.bin")?;
    let intl_data = default_intl_data_blob_ref();
    let l0_bytes = fs::read(vdir.join("es2025-base.snap"))
        .context("reading cached es2025-base.snap")?;

    let l0_sha256 = sha256_bytes(&l0_bytes);
    let l0_layer = SnapshotLayer::from_bytes(&l0_bytes).context("decoding cached L0 snapshot")?;
    let kernel = UnikernelImage::load_elf_with_capabilities(
        &elf_bytes,
        Some(&runtime_cwasm),
        [
            Some(&regex_cwasm),
            Some(&norm_cwasm),
            Some(&temporal_cwasm),
            Some(&intl_cwasm),
        ],
        (!intl_data.is_empty()).then_some(intl_data),
        (!tz_data.is_empty()).then_some(tz_data.as_slice()),
        HOST_CAP_ALL,
    )
    .context("loading cached Slot 0 image")?;
    let l0_template = MaterializedSnapshot::from_layers(&l0_layer, &[])
        .context("materializing L0 memfd CoW template")?;

    Ok(LoadedL0Cache {
        cache_dir: vdir,
        manifest,
        kernel: Arc::new(kernel),
        l0_layer,
        l0_sha256,
        l0_template: Arc::new(l0_template),
    })
}

// ---------------------------------------------------------------------------
// Shippable `.uksnap` Bundle Encoding / Decoding
// ---------------------------------------------------------------------------

impl UksnapBundle {
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let meta_bytes = serde_json::to_vec(&self.meta).context("serializing .uksnap metadata")?;
        let l1_bytes = self
            .l1_layer
            .to_bytes(true)
            .context("serializing zstd L1 layer")?;
        let meta_len = u32::try_from(meta_bytes.len()).context(".uksnap metadata too large")?;
        let unit_len = self.unit_cwasm.len() as u64;
        let l1_len = l1_bytes.len() as u64;

        let total = 8 + 4 + 4 + 8 + 8 + meta_bytes.len() + self.unit_cwasm.len() + l1_bytes.len() + 32;
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&UKSNAP_MAGIC);
        out.extend_from_slice(&UKSNAP_VERSION.to_le_bytes());
        out.extend_from_slice(&meta_len.to_le_bytes());
        out.extend_from_slice(&unit_len.to_le_bytes());
        out.extend_from_slice(&l1_len.to_le_bytes());
        out.extend_from_slice(&meta_bytes);
        out.extend_from_slice(&self.unit_cwasm);
        out.extend_from_slice(&l1_bytes);
        let digest: [u8; 32] = Sha256::digest(&out).into();
        out.extend_from_slice(&digest);
        Ok(out)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        const HEADER_LEN: usize = 8 + 4 + 4 + 8 + 8;
        ensure!(
            bytes.len() >= HEADER_LEN + 32,
            ".uksnap bundle is truncated ({} bytes)",
            bytes.len()
        );
        let (body, trailing_hash) = bytes.split_at(bytes.len() - 32);
        let actual_hash: [u8; 32] = Sha256::digest(body).into();
        ensure!(
            actual_hash.as_slice() == trailing_hash,
            ".uksnap SHA-256 verification failed (corrupted bundle)"
        );

        ensure!(&body[0..8] == UKSNAP_MAGIC.as_slice(), "bad .uksnap magic");
        let version = u32::from_le_bytes(body[8..12].try_into().unwrap());
        ensure!(
            version == UKSNAP_VERSION,
            "unsupported .uksnap version {version}"
        );
        let meta_len = u32::from_le_bytes(body[12..16].try_into().unwrap()) as usize;
        let unit_len = u64::from_le_bytes(body[16..24].try_into().unwrap()) as usize;
        let l1_len = u64::from_le_bytes(body[24..32].try_into().unwrap()) as usize;

        let expected = HEADER_LEN
            .checked_add(meta_len)
            .and_then(|n| n.checked_add(unit_len))
            .and_then(|n| n.checked_add(l1_len))
            .context(".uksnap section length overflow")?;
        ensure!(
            body.len() == expected,
            ".uksnap length mismatch: header declares {expected} bytes, got {}",
            body.len()
        );

        let mut off = HEADER_LEN;
        let meta: UksnapMetadata = serde_json::from_slice(&body[off..off + meta_len])
            .context("parsing .uksnap metadata JSON")?;
        off += meta_len;
        let unit_cwasm = body[off..off + unit_len].to_vec();
        off += unit_len;
        let l1_layer = SnapshotLayer::from_bytes(&body[off..off + l1_len])
            .context("decoding .uksnap L1 snapshot layer")?;

        Ok(Self {
            meta,
            unit_cwasm,
            l1_layer,
        })
    }

    pub fn write_to_file(&self, path: &Path) -> Result<usize> {
        let bytes = self.to_bytes()?;
        write_atomic(path, &bytes)?;
        Ok(bytes.len())
    }

    pub fn read_from_file(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::from_bytes(&bytes)
            .with_context(|| format!("decoding .uksnap bundle {}", path.display()))
    }
}

// ---------------------------------------------------------------------------
// Source Inspection, `export default` Rewrite & `--link runtime` Compilation
// ---------------------------------------------------------------------------

struct PreparedUnitSource {
    js_source: String,
    hints: crate::TypeHints,
    handler_kind: HandlerKind,
    /// An ES module entry's unit scripts (`module_entry_unit`); `js_source`
    /// is then empty.
    module_scripts: Option<Vec<String>>,
}

fn is_ts_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ts"))
}

fn is_uksnap_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("uksnap"))
}

fn is_wasm_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
}

fn is_cwasm_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cwasm"))
}

fn parse_dir_mount(spec: &str) -> Result<(String, PathBuf)> {
    let (guest_raw, host_raw) = match spec.split_once(':') {
        Some((g, h)) if !g.is_empty() && !h.is_empty() => (g, h),
        None if !spec.is_empty() => (spec, spec),
        _ => bail!("invalid --dir mount `{spec}`; expected GUEST[:HOST]"),
    };
    let guest = if guest_raw.starts_with('/') {
        guest_raw.to_owned()
    } else {
        format!("/{guest_raw}")
    };
    Ok((guest, PathBuf::from(host_raw)))
}

pub(crate) fn parse_env_spec(spec: &str) -> Result<Option<(String, String)>> {
    ensure!(!spec.is_empty(), "--env requires KEY=VAL or KEY");
    if let Some((k, v)) = spec.split_once('=') {
        ensure!(!k.is_empty(), "invalid --env `{spec}`: empty key");
        Ok(Some((k.to_owned(), v.to_owned())))
    } else {
        Ok(std::env::var(spec).ok().map(|v| (spec.to_owned(), v)))
    }
}

pub(crate) struct WasmInspection {
    pub(crate) runtime_import_id: Option<String>,
    pub(crate) needs_offscript_slot0: bool,
    pub(crate) is_js_whole_module: bool,
    pub(crate) entry_export: String,
    pub(crate) call_kind: u32,
    pub(crate) script_sources: std::collections::HashMap<(u64, u32), String>,
}

pub(crate) fn inspect_wasm_module(wasm: &[u8], explicit_export: Option<&str>) -> Result<WasmInspection> {
    use wasmparser::{CompositeInnerType, ExternalKind, Parser, Payload, TypeRef, ValType};

    let mut types: Vec<Option<(Vec<ValType>, Vec<ValType>)>> = Vec::new();
    let mut func_type_indices: Vec<u32> = Vec::new();
    let mut exports: Vec<(String, u32)> = Vec::new();
    let mut runtime_import_id: Option<String> = None;
    let mut needs_offscript_slot0 = false;
    let mut is_js_whole_module = false;

    for payload in Parser::new(0).parse_all(wasm) {
        match payload.context("parsing .wasm module")? {
            Payload::TypeSection(reader) => {
                for rec_group in reader {
                    let rec_group = rec_group.context("reading wasm rec group")?;
                    for sub_ty in rec_group.into_types() {
                        if let CompositeInnerType::Func(func_ty) = sub_ty.composite_type.inner {
                            types.push(Some((
                                func_ty.params().to_vec(),
                                func_ty.results().to_vec(),
                            )));
                        } else {
                            types.push(None);
                        }
                    }
                }
            }
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    let import = import.context("reading wasm import")?;
                    if runtime_import_id.is_none() {
                        if let Some(id) = import.module.strip_prefix("offscript-runtime:") {
                            runtime_import_id = Some(id.to_owned());
                        }
                    }
                    if matches!(
                        import.module,
                        "offscript:engines" | "offscript:intl" | "offscript:temporal"
                    ) {
                        needs_offscript_slot0 = true;
                        is_js_whole_module = true;
                    }
                    if import.module == "offscript:node" {
                        is_js_whole_module = true;
                    }
                    match import.ty {
                        TypeRef::Func(idx) | TypeRef::FuncExact(idx) => func_type_indices.push(idx),
                        _ => {}
                    }
                }
            }
            Payload::FunctionSection(reader) => {
                for ty_idx in reader {
                    func_type_indices.push(ty_idx.context("reading wasm function type")?);
                }
            }
            Payload::ExportSection(reader) => {
                for export in reader {
                    let export = export.context("reading wasm export")?;
                    if export.kind == ExternalKind::Func {
                        exports.push((export.name.to_owned(), export.index));
                    }
                }
            }
            _ => {}
        }
    }

    let sig_of = |func_idx: u32| -> Option<(&[ValType], &[ValType])> {
        let ty_idx = *func_type_indices.get(func_idx as usize)? as usize;
        let (p, r) = types.get(ty_idx)?.as_ref()?;
        Some((p.as_slice(), r.as_slice()))
    };

    let pick_call_kind = |name: &str, func_idx: u32| -> Result<u32> {
        if name == "wasi:cli/run@0.2.1#run" {
            return Ok(CALL_OFFSCRIPT_RUN);
        }
        match sig_of(func_idx) {
            Some(([], [])) => Ok(CALL_UNIT_TO_UNIT),
            Some(([], [ValType::I32])) => Ok(CALL_UNIT_TO_I32),
            Some(([], [ValType::F64])) => Ok(CALL_UNIT_TO_F64),
            Some(([ValType::F64, ValType::F64], [ValType::F64])) => Ok(CALL_F64_PAIR_TO_F64),
            Some((params, results)) => bail!(
                "unsupported entry export `{name}` signature ({params:?}) -> ({results:?}); \
                 supported: ()->(), ()->i32, ()->f64, (f64,f64)->f64, or wasi:cli/run@0.2.1#run"
            ),
            None => Ok(CALL_UNIT_TO_UNIT),
        }
    };

    let (entry_export, call_kind) = if let Some(wanted) = explicit_export {
        let &(_, func_idx) = exports
            .iter()
            .find(|(n, _)| n == wanted)
            .with_context(|| format!(".wasm module does not export function `{wanted}`"))?;
        (wanted.to_owned(), pick_call_kind(wanted, func_idx)?)
    } else if runtime_import_id.is_some()
        || exports.iter().any(|(n, _)| n == "wasi:cli/run@0.2.1#run")
    {
        ("wasi:cli/run@0.2.1#run".to_owned(), CALL_OFFSCRIPT_RUN)
    } else if let Some((_, func_idx)) = exports.iter().find(|(n, _)| n == "_start") {
        ("_start".to_owned(), pick_call_kind("_start", *func_idx)?)
    } else if let Some((_, func_idx)) = exports.iter().find(|(n, _)| n == "main") {
        ("main".to_owned(), pick_call_kind("main", *func_idx)?)
    } else {
        bail!(
            ".wasm module exports neither `wasi:cli/run@0.2.1#run`, `_start`, nor `main` \
             (pass --export NAME to select a function export)"
        );
    };

    let script_sources = parse_embedded_script_sources(wasm);
    if !script_sources.is_empty() || (call_kind == CALL_OFFSCRIPT_RUN && wasm.len() > 384 * 1024) {
        is_js_whole_module = true;
    }
    Ok(WasmInspection {
        runtime_import_id,
        needs_offscript_slot0,
        is_js_whole_module,
        entry_export,
        call_kind,
        script_sources,
    })
}

fn load_engines_only_kernel(opts: &PrewarmOptions) -> Result<UnikernelImage> {
    let base_dir = resolve_cache_dir(opts.cache_dir.as_deref())?;
    if !shared_engines_exist(&base_dir) || !base_dir.join("offscript-unikernel").is_file() {
        let _ = prewarm(opts, false)?;
    }
    let elf_bytes = fs::read(base_dir.join("offscript-unikernel"))
        .context("reading cached offscript-unikernel")?;
    let regex_cwasm = fs::read(base_dir.join("regex_engine.cwasm"))?;
    let norm_cwasm = fs::read(base_dir.join("normalizer.cwasm"))?;
    let temporal_cwasm = fs::read(base_dir.join("temporal.cwasm"))?;
    let intl_cwasm = fs::read(base_dir.join("intl.cwasm"))?;
    let tz_data = fs::read(base_dir.join("tzif.bin"))?;
    let intl_data = default_intl_data_blob_ref();
    UnikernelImage::load_elf_with_capabilities(
        &elf_bytes,
        None,
        [
            Some(&regex_cwasm),
            Some(&norm_cwasm),
            Some(&temporal_cwasm),
            Some(&intl_cwasm),
        ],
        (!intl_data.is_empty()).then_some(intl_data),
        (!tz_data.is_empty()).then_some(tz_data.as_slice()),
        HOST_CAP_ALL,
    )
    .context("loading Slot 0 ELF + lazy engines + FSI1/FSTZ1")
}

fn build_wasi_config(
    opts: &VmRunOptions,
    node_argv_script: Option<&Path>,
    standalone_argv0: Option<&Path>,
    script_sources: std::collections::HashMap<(u64, u32), String>,
) -> Option<WasiConfig> {
    let args = if let Some(script) = node_argv_script {
        let exe = std::env::current_exe()
            .map_or_else(|_| "offscript".into(), |p| p.to_string_lossy().into_owned());
        let abs = std::path::absolute(script)
            .unwrap_or_else(|_| script.to_path_buf())
            .to_string_lossy()
            .into_owned();
        [exe, abs]
            .into_iter()
            .chain(opts.args.iter().cloned())
            .collect()
    } else if let Some(prog) = standalone_argv0 {
        if opts.args.is_empty() && opts.env.is_empty() && opts.dir_mounts.is_empty() {
            Vec::new()
        } else {
            let name = prog
                .file_name()
                .map_or_else(|| prog.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
            std::iter::once(name)
                .chain(opts.args.iter().cloned())
                .collect()
        }
    } else {
        opts.args.clone()
    };

    let cwd = if node_argv_script.is_some() {
        Some("/".to_owned())
    } else {
        None
    };

    let cfg = WasiConfig {
        args,
        env: opts.env.clone(),
        cwd,
        preopens: opts.dir_mounts.clone(),
        read_only_preopens: Vec::new(),
        stdin: Vec::new(),
        script_sources,
    };
    if cfg.has_host_data() || !cfg.script_sources.is_empty() {
        Some(cfg)
    } else {
        None
    }
}

/// Inspect JS source with `oxc_parser` to:
/// 1. Detect top-level `export default ...` and rewrite it into `var __offscript_vm_default = ...`
/// 2. Detect free top-level `serve(...)` calls (when no local `function serve` exists)
/// 3. Detect direct `__es.module_host = ...` assignments
pub(crate) fn analyze_and_prepare_http_source(
    js: &str,
    force_http: bool,
) -> (String, HandlerKind) {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, js, SourceType::mjs()).parse();

    let mut export_default_rewrite: Option<(usize, usize)> = None;
    let mut defines_local_serve = false;
    let mut calls_serve = false;
    let mut assigns_module_host = false;

    for stmt in &parsed.program.body {
        match stmt {
            Statement::ExportDefaultDeclaration(decl) => {
                let decl_start = decl.span.start as usize;
                let inner_start = match &decl.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(f) => f.span.start as usize,
                    ExportDefaultDeclarationKind::ClassDeclaration(c) => c.span.start as usize,
                    other => other.span().start as usize,
                };
                if decl_start < inner_start && inner_start <= js.len() {
                    export_default_rewrite = Some((decl_start, inner_start));
                }
            }
            Statement::FunctionDeclaration(f) => {
                if f.id.as_ref().is_some_and(|id| id.name == "serve") {
                    defines_local_serve = true;
                }
            }
            Statement::ExpressionStatement(expr_stmt) => match &expr_stmt.expression {
                Expression::CallExpression(call) => {
                    if let Expression::Identifier(id) = &call.callee {
                        if id.name == "serve" {
                            calls_serve = true;
                        }
                    }
                }
                Expression::AssignmentExpression(assign) => {
                    let span = assign.left.span();
                    if let Some(lhs) = js.get(span.start as usize..span.end as usize) {
                        if lhs.contains("__es.module_host") {
                            assigns_module_host = true;
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    if !assigns_module_host && js.contains("__es.module_host") {
        assigns_module_host = true;
    }

    let wants_http_shim =
        export_default_rewrite.is_some() || (calls_serve && !defines_local_serve) || force_http;

    if !wants_http_shim {
        let kind = if assigns_module_host {
            HandlerKind::Raw
        } else {
            HandlerKind::Script
        };
        return (js.to_owned(), kind);
    }

    // Rewrite `export default <expr>` -> `var __offscript_vm_default = <expr>`.
    let body_js = if let Some((start, end)) = export_default_rewrite {
        let mut out = String::with_capacity(js.len() + 32);
        out.push_str(&js[..start]);
        out.push_str("var __offscript_vm_default = ");
        out.push_str(&js[end..]);
        out
    } else {
        js.to_owned()
    };

    // If the user explicitly wrote a raw `__es.module_host` handler without
    // `serve(...)` or `export default`, keep `HandlerKind::Raw` even under `vm serve`.
    if assigns_module_host && export_default_rewrite.is_none() && !calls_serve {
        return (body_js, HandlerKind::Raw);
    }

    let lazy = if lazy_request_safe(&parsed.program) { "true" } else { "false" };
    let mut wrapped =
        String::with_capacity(VM_HTTP_PRELUDE.len() + body_js.len() + VM_HTTP_EPILOGUE.len() + 4);
    wrapped.push_str(VM_HTTP_PRELUDE);
    wrapped.push('\n');
    wrapped.push_str(&body_js);
    wrapped.push('\n');
    wrapped.push_str(&VM_HTTP_EPILOGUE.replacen("__OFFSCRIPT_VM_LAZY_REQUEST__", lazy, 1));
    (wrapped, HandlerKind::Http)
}

/// Whether handler code can observe that a lazy `VmRequest` is not a real
/// `Request`. Lazy requests are used only when the source never references
/// `Request` except as an `instanceof` operand, never names `fetch`, and has
/// no code the scan cannot see (`eval`, `Function`, imports, `with`, global
/// object access, `.constructor`).
fn lazy_request_safe(program: &oxc_ast::ast::Program<'_>) -> bool {
    use oxc_ast::ast::*;
    use oxc_ast_visit::{Visit, walk};
    struct Guard {
        safe: bool,
    }
    impl<'a> Visit<'a> for Guard {
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            if matches!(
                id.name.as_str(),
                "Request"
                    | "fetch"
                    | "eval"
                    | "Function"
                    | "globalThis"
                    | "self"
                    | "window"
                    | "global"
                    | "Reflect"
                    | "structuredClone"
                    | "require"
            ) {
                self.safe = false;
            }
        }
        fn visit_binary_expression(&mut self, e: &BinaryExpression<'a>) {
            if e.operator == BinaryOperator::Instanceof
                && matches!(e.right.without_parentheses(), Expression::Identifier(id) if id.name == "Request")
            {
                self.visit_expression(&e.left);
                return;
            }
            walk::walk_binary_expression(self, e);
        }
        fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
            if m.property.name == "constructor" {
                self.safe = false;
            }
            walk::walk_static_member_expression(self, m);
        }
        fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
            self.safe = false;
        }
        fn visit_import_declaration(&mut self, _: &ImportDeclaration<'a>) {
            self.safe = false;
        }
        fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
            self.safe = false;
        }
    }
    let mut guard = Guard { safe: true };
    guard.visit_program(program);
    guard.safe
}

/// Bounded local ES module import-graph check enabling `VmRequest` in `Split L0+L1`
/// (`module_entry_unit`) and `VM_HTTP_EPILOGUE` module fallbacks.
///
/// Traverses static imports and re-exports across reachable local `.js`/`.mjs`
/// files (up to 256 local modules, stopping at `node_modules` package boundaries
/// where `web_fetch.js`'s `vmUnwrap` hook transparently materializes `VmRequest`
/// if passed to `new Request(...)` or `fetch(...)`). Falls back to `false` on
/// dynamic `import()`, `with`, `eval`/`Function`/`Reflect`/`structuredClone`,
/// prototype/constructor reflection, or direct `Request` brand checks other
/// than `x instanceof Request`.
fn can_use_lazy_vm_request_for_module_entry(entry_path: &Path, entry_source: &str) -> bool {
    use crate::modules::{node_cjs, node_resolve};
    use oxc_ast::ast::*;
    use oxc_ast_visit::{Visit, walk};
    use std::collections::{HashSet, VecDeque};

    const MAX_LOCAL_MODULES: usize = 256;

    fn is_in_node_modules(path: &Path) -> bool {
        path.components()
            .any(|c| matches!(c, std::path::Component::Normal(n) if n == "node_modules"))
    }

    fn is_local_or_subpath_specifier(spec: &str) -> bool {
        spec.starts_with("./")
            || spec.starts_with("../")
            || spec.starts_with('/')
            || spec.starts_with('#')
            || spec.starts_with("file://")
    }

    struct ModuleGuard {
        safe: bool,
    }
    impl<'a> Visit<'a> for ModuleGuard {
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            if matches!(
                id.name.as_str(),
                "Request"
                    | "fetch"
                    | "eval"
                    | "Function"
                    | "globalThis"
                    | "self"
                    | "window"
                    | "global"
                    | "Reflect"
                    | "structuredClone"
                    | "require"
            ) {
                self.safe = false;
            }
        }
        fn visit_binary_expression(&mut self, e: &BinaryExpression<'a>) {
            if e.operator == BinaryOperator::Instanceof
                && matches!(e.right.without_parentheses(), Expression::Identifier(id) if id.name == "Request")
            {
                self.visit_expression(&e.left);
                return;
            }
            walk::walk_binary_expression(self, e);
        }
        fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
            if matches!(
                m.property.name.as_str(),
                "constructor" | "getPrototypeOf" | "__proto__"
            ) {
                self.safe = false;
            }
            walk::walk_static_member_expression(self, m);
        }
        fn visit_computed_member_expression(&mut self, m: &ComputedMemberExpression<'a>) {
            if let Expression::StringLiteral(s) = m.expression.without_parentheses()
                && matches!(
                    s.value.as_str(),
                    Some("constructor" | "getPrototypeOf" | "__proto__")
                )
            {
                self.safe = false;
            }
            walk::walk_computed_member_expression(self, m);
        }
        fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
            self.safe = false;
        }
        fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
            self.safe = false;
        }
    }

    let Ok(root) = fs::canonicalize(entry_path) else {
        return false;
    };
    let resolver = node_resolve::Resolver::new();
    let mut visited = HashSet::new();
    visited.insert(root.clone());
    let mut queue = VecDeque::new();
    queue.push_back((root, Some(entry_source.to_owned())));

    while let Some((mod_path, maybe_src)) = queue.pop_front() {
        let src = match maybe_src {
            Some(s) => s,
            None => {
                let Ok(s) = fs::read_to_string(&mod_path) else {
                    return false;
                };
                s
            }
        };
        if node_cjs::is_commonjs(&resolver, &mod_path, &src) {
            return false;
        }
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &src, SourceType::mjs()).parse();
        if !parsed.diagnostics.is_empty() {
            return false;
        }
        let mut guard = ModuleGuard { safe: true };
        guard.visit_program(&parsed.program);
        if !guard.safe {
            return false;
        }

        for stmt in &parsed.program.body {
            let (source, clause) = match stmt {
                Statement::ImportDeclaration(d) => {
                    if d.phase.is_some() {
                        return false;
                    }
                    (&d.source, d.with_clause.as_deref())
                }
                Statement::ExportFromDeclaration(d) => (&d.source, d.with_clause.as_deref()),
                Statement::ExportAllDeclaration(d) => (&d.source, d.with_clause.as_deref()),
                _ => continue,
            };
            let attr_kind = crate::oxc_module::attributes(clause);
            if attr_kind == 1 || attr_kind == 2 {
                continue;
            }
            let Some(spec) = source.value.as_str() else {
                return false;
            };
            if spec == "node:vm" || spec == "vm" {
                return false;
            }
            if spec.starts_with("node:") {
                continue;
            }
            let resolved = if let Some(fp) = spec.strip_prefix("file://") {
                Some(PathBuf::from(fp))
            } else {
                match resolver.resolve(&mod_path, spec, node_resolve::Mode::Import) {
                    Ok(Some(p)) => Some(p),
                    _ if is_local_or_subpath_specifier(spec) => return false,
                    _ => None,
                }
            };
            if let Some(target_path) = resolved {
                let Ok(canon) = fs::canonicalize(&target_path) else {
                    return false;
                };
                if !is_in_node_modules(&canon) && visited.insert(canon.clone()) {
                    if visited.len() > MAX_LOCAL_MODULES {
                        return false;
                    }
                    queue.push_back((canon, None));
                }
            }
        }
    }
    true
}

fn load_and_prepare_js_source(
    path: &Path,
    mode_js: bool,
    force_http: bool,
) -> Result<PreparedUnitSource> {
    let raw = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let is_ts = is_ts_path(path);
    if is_ts && !mode_js {
        bail!(
            "TypeScript input {} requires --mode js for ES2025+ VM snapshots/serving",
            path.display()
        );
    }

    let (js, hints) = if is_ts {
        // Check TypeScript with HTTP globals (`serve`, `Request`, `Response`, `Headers`)
        // available so both plain TS scripts and HTTP TS servers type-check cleanly.
        crate::checked_javascript_with_node_compat_and_hints(&raw, true, false)
            .with_context(|| format!("type-checking {}", path.display()))?
    } else {
        (raw, crate::TypeHints::default())
    };

    if !is_ts && let Some((scripts, handler_kind)) = module_entry_unit(path, &js, force_http)? {
        return Ok(PreparedUnitSource {
            js_source: String::new(),
            hints,
            handler_kind,
            module_scripts: Some(scripts),
        });
    }

    let (js_source, handler_kind) = analyze_and_prepare_http_source(&js, force_http);
    Ok(PreparedUnitSource {
        js_source,
        hints,
        handler_kind,
        module_scripts: None,
    })
}

/// Declarations the HTTP prelude adds for an ES module entry: the synthetic
/// entry module hands the app's namespace to `__offscript_vm_export`.
const VM_HTTP_MODULE_PRELUDE: &str = r#"
var __offscript_vm_default;
function __offscript_vm_export(ns) {
  __offscript_vm_default = ns.default;
}
"#;

/// Unit scripts for a JavaScript ES module entry: a file with `import`
/// declarations or exports other than `export default`, which a script unit
/// cannot hold. `None` keeps the script path (`analyze_and_prepare_http_source`,
/// whose `export default` rewrite also allows lazy requests).
///
/// The unit links the module graph at `$init`, the way `compile_module_entry`
/// does: the guest's dynamic backend compiles each module (sibling files and
/// `node_modules` packages, resolved as Node.js does) once, into the `L1`
/// template, so requests never compile. An HTTP app is linked through a
/// synthetic entry module next to it that imports the app's namespace and
/// hands its `default` export to the epilogue; `serve(...)` calls reach the
/// prelude's global `serve`.
fn module_entry_unit(
    path: &Path,
    js: &str,
    force_http: bool,
) -> Result<Option<(Vec<String>, HandlerKind)>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, js, SourceType::mjs()).parse();
    let mut is_module = false;
    let mut exports_default = false;
    let mut calls_serve = false;
    let mut defines_local_serve = false;
    for stmt in &parsed.program.body {
        match stmt {
            Statement::ImportDeclaration(_) | Statement::ExportAllDeclaration(_) => is_module = true,
            Statement::ExportNamedDeclaration(decl) => {
                is_module = true;
                exports_default |= decl
                    .specifiers
                    .iter()
                    .any(|s| s.exported.name() == "default");
            }
            Statement::ExportDefaultDeclaration(_) => exports_default = true,
            Statement::FunctionDeclaration(f) => {
                defines_local_serve |= f.id.as_ref().is_some_and(|id| id.name == "serve");
            }
            Statement::ExpressionStatement(e) => {
                if let Expression::CallExpression(call) = &e.expression
                    && let Expression::Identifier(id) = &call.callee
                {
                    calls_serve |= id.name == "serve";
                }
            }
            _ => {}
        }
    }
    if !is_module {
        return Ok(None);
    }
    crate::early_errors::module(js).with_context(|| path.display().to_string())?;
    let path = fs::canonicalize(path).with_context(|| format!("reading {}", path.display()))?;
    let calls_serve = calls_serve && !defines_local_serve;
    let assigns_module_host = js.contains("__es.module_host");
    let http = exports_default || calls_serve || force_http;
    let kind = if assigns_module_host && !exports_default && !calls_serve {
        HandlerKind::Raw
    } else if http {
        HandlerKind::Http
    } else {
        HandlerKind::Script
    };
    let (key, source) = if kind == HandlerKind::Http {
        let dir = path.parent().context("an ES module entry has a parent directory")?;
        let entry = dir.join("__offscript_vm_entry__.mjs");
        let source = format!(
            "import * as __offscript_vm_ns from {};\n__offscript_vm_export(__offscript_vm_ns);\n",
            serde_json::to_string(&file_url(&path))?
        );
        (entry.to_string_lossy().into_owned(), source)
    } else {
        (path.to_string_lossy().into_owned(), js.to_owned())
    };
    let link = format!(
        "__es.module_set_file_urls(); __es.module_link_entry({}, {});",
        serde_json::to_string(&key)?,
        serde_json::to_string(&source)?
    );
    let mut scripts = Vec::with_capacity(6);
    if kind == HandlerKind::Http {
        scripts.push(format!("{VM_HTTP_PRELUDE}{VM_HTTP_MODULE_PRELUDE}"));
    }
    scripts.push(link);
    scripts.push("__es.module_evaluate_entry();".to_owned());
    scripts.push("__fsDrain();".to_owned());
    scripts.push("__es.module_check();".to_owned());
    if kind == HandlerKind::Http {
        let lazy = if can_use_lazy_vm_request_for_module_entry(&path, js) {
            "true"
        } else {
            "false"
        };
        scripts.push(VM_HTTP_EPILOGUE.replacen("__OFFSCRIPT_VM_LAZY_REQUEST__", lazy, 1));
    }
    Ok(Some((scripts, kind)))
}

/// `file://` URL of an absolute path, percent-encoding all but unreserved
/// characters and `/`.
fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut url = String::with_capacity(text.len() + 8);
    url.push_str("file://");
    for &b in text.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

fn compile_unit_to_cwasm(prepared: &PreparedUnitSource) -> Result<(Vec<u8>, f64, f64)> {
    crate::set_wat_text(false);
    let t_compile = Instant::now();
    let options = crate::JavascriptOptions::default();
    let enable_tier2 = prepared.handler_kind != HandlerKind::Script;
    let artifact = match &prepared.module_scripts {
        Some(scripts) => {
            let scripts: Vec<&str> = scripts.iter().map(String::as_str).collect();
            crate::units::on_compiler_thread(|| {
                let _tier2 = enable_tier2.then(crate::tier2::CompileScope::enter);
                crate::units::runtime_metadata(crate::units::Variant::Script, options)?
                    .compile(&scripts, |_, _| {})
            })
            .context("compiling --link runtime ES module entry unit")?
        }
        None => crate::units::on_compiler_thread(|| {
            let _tier2 = enable_tier2.then(crate::tier2::CompileScope::enter);
            let rt = crate::units::runtime_metadata(crate::units::Variant::Script, options)?;
            crate::units::compile_script_in_runtime(&rt, &prepared.js_source, &prepared.hints)
        })
        .context("compiling --link runtime script unit")?,
    };
    let compile_ms = t_compile.elapsed().as_secs_f64() * 1000.0;

    let t_pre = Instant::now();
    let unit_cwasm = precompile_for_unikernel(&artifact.wasm, DEFAULT_GC_HEAP_BYTES)
        .context("precompiling unit.cwasm for unikernel")?;
    let precompile_ms = t_pre.elapsed().as_secs_f64() * 1000.0;
    Ok((unit_cwasm, compile_ms, precompile_ms))
}

fn default_offscript_run_request() -> RunRequest<'static> {
    RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: DEFAULT_GC_HEAP_BYTES,
        slot3_size_bytes: DEFAULT_SLOT3_SIZE,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// Deliverable 2: `offscript vm snapshot`
// ---------------------------------------------------------------------------

pub fn create_snapshot(opts: &SnapshotOptions) -> Result<SnapshotReport> {
    let t_total = Instant::now();
    let prewarm_opts = PrewarmOptions {
        cache_dir: opts.cache_dir.clone(),
        unikernel_elf: opts.unikernel_elf.clone(),
    };
    let rt_id = current_script_runtime_id()?;
    let cache = load_or_prewarm(&prewarm_opts, Some(&rt_id))?;

    let prepared = load_and_prepare_js_source(&opts.input, opts.mode_js, opts.force_http)?;
    let (unit_cwasm, compile_ms, precompile_ms) =
        compile_unit_to_cwasm(&prepared)?;

    let t_ckpt = Instant::now();
    let kvm = offscript_unikernel_vmm::ring_backend::open_kvm().context("opening /dev/kvm for L1 snapshot capture")?;
    let mut vm = WarmVm::restore_from_layers(
        &kvm,
        &cache.kernel,
        &cache.l0_template,
        &[],
        Some(&unit_cwasm),
        fresh_rng_seed(),
        1,
    )
    .context("booting L0 VM for L1 checkpoint")?;
    vm.set_dynamic_backend(Some(Box::new(
        crate::unikernel_dynamic::OffscriptDynamicBackend::new(
            crate::unikernel_dynamic::DynamicBackendConfig {
                gc_heap_initial_bytes: DEFAULT_GC_HEAP_BYTES,
                module_base_dir: opts.input.parent().map(Path::to_path_buf),
                ..Default::default()
            },
        ),
    )));

    let enable_request_loop = prepared.handler_kind != HandlerKind::Script;
    let req = default_offscript_run_request();
    let (l1_layer, init_console) = vm
        .run_to_l1_checkpoint(&req, cache.l0_sha256, enable_request_loop)
        .context("running $init to HC_READY_FOR_REQUEST (L1 checkpoint)")?;
    drop(vm);
    let checkpoint_ms = t_ckpt.elapsed().as_secs_f64() * 1000.0;

    let l1_pages = l1_layer.pages.len();
    let l1_snap_bytes = l1_layer.to_bytes(true)?.len();
    let entry_name = opts
        .input
        .file_name()
        .map_or_else(|| opts.input.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());

    let bundle = UksnapBundle {
        meta: UksnapMetadata {
            format_version: UKSNAP_VERSION,
            entry_name,
            handler_kind: prepared.handler_kind,
            request_loop: enable_request_loop,
            runtime_id: cache.manifest.runtime_id.clone(),
            slot0_sha256: cache.manifest.slot0_sha256.clone(),
            slot1_sha256: hex_encode(&sha256_bytes(&unit_cwasm)),
            l0_sha256: cache.manifest.l0_sha256.clone(),
            slot3_size_bytes: cache.manifest.slot3_size_bytes,
            gc_heap_initial_bytes: cache.manifest.gc_heap_initial_bytes,
            l1_pages,
            init_console,
        },
        unit_cwasm,
        l1_layer,
    };

    let bundle_bytes = bundle.write_to_file(&opts.output)?;
    Ok(SnapshotReport {
        output: opts.output.clone(),
        bundle_bytes,
        unit_cwasm_bytes: bundle.unit_cwasm.len(),
        l1_snap_bytes,
        l1_pages,
        handler_kind: prepared.handler_kind,
        compile_ms,
        precompile_ms,
        checkpoint_ms,
        total_ms: t_total.elapsed().as_secs_f64() * 1000.0,
    })
}

// ---------------------------------------------------------------------------
// Deliverable 3: `offscript vm run`
// ---------------------------------------------------------------------------

pub fn run_vm(opts: &VmRunOptions) -> Result<VmRunResult> {
    // One-shot microVMs get a private Slot 3 with lazily faulted 2 MiB THPs and
    // no dirty log (2 MiB stage-1 x 2 MiB stage-2 on the GC heap, ~4% faster
    // on GC-heavy JS, docs/unikernel-stage1-hugepages.md). `--vm-stats` keeps
    // 4 KiB + dirty logging so it can report the dirty Slot 3 footprint.
    let oneshot_hugepages = if opts.vm_stats {
        HugepageMode::default()
    } else {
        HugepageMode::FullCompute2M
    };
    let prewarm_opts = PrewarmOptions {
        cache_dir: opts.cache_dir.clone(),
        unikernel_elf: opts.unikernel_elf.clone(),
    };

    // Case 1: Prebuilt `.uksnap` bundle (layered `L0 + L1` CoW restore).
    if is_uksnap_path(&opts.input) {
        let bundle = UksnapBundle::read_from_file(&opts.input)?;
        let cache = load_or_prewarm(&prewarm_opts, None)?;
        ensure!(
            cache.manifest.slot0_sha256 == bundle.meta.slot0_sha256,
            ".uksnap was built against a different L0 Slot 0 ({} != {}); run `offscript vm prewarm` or rebuild the snapshot",
            &bundle.meta.slot0_sha256[..16],
            &cache.manifest.slot0_sha256[..16],
        );

        let kvm = offscript_unikernel_vmm::ring_backend::open_kvm().context("opening /dev/kvm")?;
        let t_setup = Instant::now();
        let mut vm = WarmVm::restore_from_layers(
            &kvm,
            &cache.kernel,
            &cache.l0_template,
            &[&bundle.l1_layer],
            Some(&bundle.unit_cwasm),
            fresh_rng_seed(),
            1,
        )
        .context("restoring [L0 + L1] VM from .uksnap")?;
        vm.set_dynamic_backend(Some(Box::new(
            crate::unikernel_dynamic::OffscriptDynamicBackend::new(
                crate::unikernel_dynamic::DynamicBackendConfig {
                    gc_heap_initial_bytes: bundle.meta.gc_heap_initial_bytes,
                    eval_tier0: opts.eval_tier0.unwrap_or(true),
                    eval_tier_threshold: opts.tier_threshold.unwrap_or(1000),
                    module_base_dir: opts.input.parent().map(Path::to_path_buf),
                    ..Default::default()
                },
            ),
        )));
        let setup_us = t_setup.elapsed().as_micros() as u64;

        if let Some(ref payload) = opts.request {
            ensure!(
                bundle.meta.request_loop,
                "--request requires a .uksnap captured with a request handler"
            );
            // One-shot: drain the dirty log so `--vm-stats` reports `dirty_kib`.
            let rep = vm.serve_request_measuring_dirty(payload.as_bytes())?;
            let _ = vm.shutdown();
            return Ok(VmRunResult {
                stdout: rep.response,
                kind: "uksnap-request",
                setup_us,
                kvm_run_us: rep.kvm_run_micros,
                dirty_kib: rep.dirty_slot3_pages * 4,
                demand_pfs: 0,
                exits: rep.exits,
                trap_count: 0,
            });
        }

        if bundle.meta.request_loop {
            let t_run = Instant::now();
            vm.shutdown().context("cleanly shutting down L1 request-loop VM")?;
            let kvm_run_us = t_run.elapsed().as_micros() as u64;
            return Ok(VmRunResult {
                stdout: bundle.meta.init_console,
                kind: "uksnap-l1",
                setup_us,
                kvm_run_us,
                dirty_kib: 0,
                demand_pfs: 0,
                exits: 1,
                trap_count: 0,
            });
        }

        let report = vm
            .resume_to_completion()
            .context("resuming .uksnap VM to completion")?;
        ensure!(
            report.status == STATUS_OK,
            "guest exited with status {}: {}",
            report.status,
            report.console
        );
        let mut stdout = bundle.meta.init_console;
        stdout.push_str(&report.console);
        return Ok(VmRunResult {
            stdout,
            kind: "uksnap-l1",
            setup_us,
            kvm_run_us: report.kvm_run_micros,
            dirty_kib: report.dirty_slot3_pages * 4,
            demand_pfs: report.demand_commits,
            exits: report.exits,
            trap_count: report.trap_count,
        });
    }

    // Case 1b: Direct `.wasm` or `.cwasm` execution (split `--link runtime`
    // unit, whole/native Offscript Wasm, or standalone WASI/core `.wasm`).
    if is_wasm_path(&opts.input) || is_cwasm_path(&opts.input) {
        let bytes = fs::read(&opts.input)
            .with_context(|| format!("reading {}", opts.input.display()))?;
        let kvm = offscript_unikernel_vmm::ring_backend::open_kvm().context("opening /dev/kvm")?;

        if is_cwasm_path(&opts.input) {
            let cache_dir = resolve_cache_dir(opts.cache_dir.as_deref()).ok();
            let elf_path = find_unikernel_elf(opts.unikernel_elf.as_deref(), cache_dir.as_deref())?;
            let elf_bytes = fs::read(&elf_path)
                .with_context(|| format!("reading unikernel ELF {}", elf_path.display()))?;
            let kernel = UnikernelImage::load_elf(&elf_bytes)?;
            let wasi_cfg = build_wasi_config(
                opts,
                None,
                Some(&opts.input),
                std::collections::HashMap::new(),
            );
            let export_name = opts.export.as_deref().unwrap_or("wasi:cli/run@0.2.1#run");
            let call_kind = if opts.export.is_some() {
                CALL_UNIT_TO_UNIT
            } else {
                CALL_OFFSCRIPT_RUN
            };
            let req = RunRequest {
                export_name,
                call_kind,
                gc_heap_initial_bytes: DEFAULT_GC_HEAP_BYTES,
                slot3_size_bytes: DEFAULT_SLOT3_SIZE,
                wasi: wasi_cfg.as_ref(),
                hugepage_mode: oneshot_hugepages,
                ..Default::default()
            };
            let report = run_cwasm_once(&kvm, &kernel, &bytes, &req)
                .context("running precompiled .cwasm microVM")?;
            ensure!(
                report.status == STATUS_OK,
                "guest exited with status {} (code={}): {}",
                report.status,
                report.result_i32(),
                report.console
            );
            return Ok(VmRunResult {
                stdout: report.console,
                kind: "cwasm",
                setup_us: report.vm_setup_micros,
                kvm_run_us: report.kvm_run_micros,
                dirty_kib: report.dirty_slot3_pages * 4,
                demand_pfs: report.demand_commits,
                exits: report.exits,
                trap_count: report.trap_count,
            });
        }

        let info = inspect_wasm_module(&bytes, opts.export.as_deref())?;

        // Subcase A: `--link runtime` split Offscript unit -> execute on matching L0 snapshot!
        if let Some(ref rt_id) = info.runtime_import_id {
            let std_id = current_script_runtime_id_for(false)?;
            let node_id = current_script_runtime_id_for(true)?;
            let use_node_compat = if rt_id == &node_id {
                true
            } else if rt_id == &std_id {
                false
            } else {
                opts.node_compat
            };
            let cache = load_or_prewarm_variant(&prewarm_opts, Some(rt_id), use_node_compat)?;
            let unit_cwasm = precompile_for_unikernel(&bytes, DEFAULT_GC_HEAP_BYTES)
                .context("precompiling split .wasm unit for unikernel")?;
            let wasi_cfg = build_wasi_config(
                opts,
                use_node_compat.then_some(opts.input.as_path()),
                (!use_node_compat).then_some(opts.input.as_path()),
                info.script_sources,
            );
            let t_setup = Instant::now();
            let mut vm = WarmVm::restore_from_layers(
                &kvm,
                &cache.kernel,
                &cache.l0_template,
                &[],
                Some(&unit_cwasm),
                fresh_rng_seed(),
                1,
            )
            .context("restoring L0 VM for .wasm runtime unit")?;
            // Linked ES module units compile their embedded modules (and
            // `node:` built-ins) at `$init`, against the runtime in Slot 0.
            vm.set_dynamic_backend(Some(Box::new(
                crate::unikernel_dynamic::OffscriptDynamicBackend::new(
                    crate::unikernel_dynamic::DynamicBackendConfig {
                        options: crate::JavascriptOptions {
                            node_compat: use_node_compat,
                            ..Default::default()
                        },
                        gc_heap_initial_bytes: DEFAULT_GC_HEAP_BYTES,
                        eval_tier0: opts.eval_tier0.unwrap_or(true),
                        eval_tier_threshold: opts.tier_threshold.unwrap_or(1000),
                        module_base_dir: opts.input.parent().map(Path::to_path_buf),
                        ..Default::default()
                    },
                ),
            )));
            let setup_us = t_setup.elapsed().as_micros() as u64;
            let req = RunRequest {
                export_name: &info.entry_export,
                call_kind: info.call_kind,
                gc_heap_initial_bytes: DEFAULT_GC_HEAP_BYTES,
                slot3_size_bytes: DEFAULT_SLOT3_SIZE,
                wasi: wasi_cfg.as_ref(),
                ..Default::default()
            };
            let report = vm
                .run_to_completion(&req)
                .context("executing split .wasm unit on L0 microVM")?;
            ensure!(
                report.status == STATUS_OK,
                "guest exited with status {} (code={}): {}",
                report.status,
                report.result_i32(),
                report.console
            );
            return Ok(VmRunResult {
                stdout: report.console,
                kind: if use_node_compat {
                    "wasm-unit-node"
                } else {
                    "wasm-unit-l0"
                },
                setup_us,
                kvm_run_us: report.kvm_run_micros,
                dirty_kib: report.dirty_slot3_pages * 4,
                demand_pfs: report.demand_commits,
                exits: report.exits,
                trap_count: report.trap_count,
            });
        }

        // Subcase B: Whole / Native Offscript `.wasm` OR standalone WASI/core `.wasm`.
        let (gc_heap, slot3_size, kernel, kind) = if info.needs_offscript_slot0 {
            let kernel = load_engines_only_kernel(&prewarm_opts)?;
            (
                DEFAULT_GC_HEAP_BYTES,
                DEFAULT_SLOT3_SIZE,
                kernel,
                "wasm-offscript-whole",
            )
        } else {
            let cache_dir = resolve_cache_dir(opts.cache_dir.as_deref()).ok();
            let elf_path = find_unikernel_elf(opts.unikernel_elf.as_deref(), cache_dir.as_deref())?;
            let elf_bytes = fs::read(&elf_path)
                .with_context(|| format!("reading unikernel ELF {}", elf_path.display()))?;
            let kernel = UnikernelImage::load_elf(&elf_bytes)?;
            if info.is_js_whole_module {
                (
                    DEFAULT_GC_HEAP_BYTES,
                    DEFAULT_SLOT3_SIZE,
                    kernel,
                    "wasm-offscript-whole",
                )
            } else {
                let kind = if info.call_kind == CALL_OFFSCRIPT_RUN {
                    "wasm-native"
                } else {
                    "wasm-wasi"
                };
                (NATIVE_GC_HEAP_BYTES, NATIVE_SLOT3_SIZE, kernel, kind)
            }
        };

        let cwasm = precompile_for_unikernel(&bytes, gc_heap)
            .context("precompiling .wasm for unikernel")?;
        let wasi_cfg = build_wasi_config(
            opts,
            opts.node_compat.then_some(opts.input.as_path()),
            (!opts.node_compat).then_some(opts.input.as_path()),
            info.script_sources,
        );
        let req = RunRequest {
            export_name: &info.entry_export,
            call_kind: info.call_kind,
            gc_heap_initial_bytes: gc_heap,
            slot3_size_bytes: slot3_size,
            wasi: wasi_cfg.as_ref(),
            hugepage_mode: oneshot_hugepages,
            ..Default::default()
        };
        let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req)
            .context("running .wasm microVM")?;
        ensure!(
            report.status == STATUS_OK,
            "guest exited with status {} (code={}): {}",
            report.status,
            report.result_i32(),
            report.console
        );
        return Ok(VmRunResult {
            stdout: report.console,
            kind,
            setup_us: report.vm_setup_micros,
            kvm_run_us: report.kvm_run_micros,
            dirty_kib: report.dirty_slot3_pages * 4,
            demand_pfs: report.demand_commits,
            exits: report.exits,
            trap_count: report.trap_count,
        });
    }

    let is_ts = is_ts_path(&opts.input);
    let mode = opts.mode.unwrap_or(if is_ts && !opts.node_compat {
        RunMode::Native
    } else {
        RunMode::Js
    });
    ensure!(
        is_ts || mode == RunMode::Js,
        "--native / --mode native requires TypeScript (.ts) input"
    );
    ensure!(
        !(opts.node_compat && mode == RunMode::Native),
        "--node-compat requires ES2025+ JS mode (not --mode native)"
    );

    // Case 2: Strict Native `.ts` -> `compile_native` -> `.cwasm` -> `run_cwasm_once`.
    if mode == RunMode::Native {
        crate::set_wat_text(false);
        let source = fs::read_to_string(&opts.input)
            .with_context(|| format!("reading {}", opts.input.display()))?;
        let artifact = crate::compile_native(&source).context(
            "native TypeScript compilation (pass --mode js for the ES2025+ JS backend)",
        )?;
        let cwasm = precompile_for_unikernel(&artifact.wasm, NATIVE_GC_HEAP_BYTES)
            .context("precompiling native TS .cwasm")?;

        let cache_dir = resolve_cache_dir(opts.cache_dir.as_deref()).ok();
        let elf_path = find_unikernel_elf(opts.unikernel_elf.as_deref(), cache_dir.as_deref())?;
        let elf_bytes = fs::read(&elf_path)
            .with_context(|| format!("reading unikernel ELF {}", elf_path.display()))?;
        let kernel = UnikernelImage::load_elf(&elf_bytes)?;
        let kvm = offscript_unikernel_vmm::ring_backend::open_kvm().context("opening /dev/kvm")?;

        let wasi_cfg = build_wasi_config(
            opts,
            None,
            None,
            parse_embedded_script_sources(&artifact.wasm),
        );
        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: NATIVE_GC_HEAP_BYTES,
            slot3_size_bytes: NATIVE_SLOT3_SIZE,
            wasi: wasi_cfg.as_ref(),
            hugepage_mode: oneshot_hugepages,
            ..Default::default()
        };
        let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req)
            .context("running native TS microVM")?;
        ensure!(
            report.status == STATUS_OK,
            "guest exited with status {}: {}",
            report.status,
            report.console
        );
        return Ok(VmRunResult {
            stdout: report.console,
            kind: "native-ts",
            setup_us: report.vm_setup_micros,
            kvm_run_us: report.kvm_run_micros,
            dirty_kib: report.dirty_slot3_pages * 4,
            demand_pfs: report.demand_commits,
            exits: report.exits,
            trap_count: report.trap_count,
        });
    }

    // Case 3: ES2025+ (or `--node-compat`) `.js`, `.mjs`/`--module`, `--tiered`/`--lazy`, or `.ts --mode js`.
    let node_compat = opts.node_compat;
    let js_opts = crate::JavascriptOptions {
        node_compat,
        ..Default::default()
    };
    crate::set_wat_text(false);
    let lang = if is_ts {
        crate::modules::Language::TypeScript
    } else {
        crate::modules::Language::JavaScript
    };

    // Subcase 3a: `--node-compat` ES module graph (e.g. `import ... from "node:fs"`) ->
    // compile statically via `module_bundle::compile_graph` and execute directly in Ring-0 KVM.
    if node_compat
        && let Some((graph, _)) =
            crate::modules::bundle_native_with_options(&opts.input, lang, node_compat)?
    {
        let compiled = on_large_stack(move || crate::module_bundle::compile_graph(graph, js_opts))
            .context("compiling ES module graph")?;
        let script_sources = parse_embedded_script_sources(&compiled.wasm);
        let cwasm = precompile_for_unikernel(&compiled.wasm, DEFAULT_GC_HEAP_BYTES)
            .context("precompiling ES module graph .cwasm for unikernel")?;
        let kernel = load_engines_only_kernel(&prewarm_opts)?;
        let kvm = offscript_unikernel_vmm::ring_backend::open_kvm().context("opening /dev/kvm")?;
        let wasi_cfg = build_wasi_config(
            opts,
            node_compat.then_some(opts.input.as_path()),
            None,
            script_sources,
        );
        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: DEFAULT_GC_HEAP_BYTES,
            slot3_size_bytes: DEFAULT_SLOT3_SIZE,
            wasi: wasi_cfg.as_ref(),
            hugepage_mode: oneshot_hugepages,
            ..Default::default()
        };
        let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req)
            .context("running ES module app in microVM")?;
        ensure!(
            report.status == STATUS_OK,
            "guest exited with status {} (code={}): {}",
            report.status,
            report.result_i32(),
            report.console
        );
        return Ok(VmRunResult {
            stdout: report.console,
            kind: "node-compat-esm",
            setup_us: report.vm_setup_micros,
            kvm_run_us: report.kvm_run_micros,
            dirty_kib: report.dirty_slot3_pages * 4,
            demand_pfs: report.demand_commits,
            exits: report.exits,
            trap_count: report.trap_count,
        });
    }

    // Subcase 3b: Boot directly on cached `L0` CoW (ES2025+ or `--node-compat`, `.mjs`, `--tiered`, `--lazy`).
    let rt_id = current_script_runtime_id_for(node_compat)?;
    let cache = load_or_prewarm_variant(&prewarm_opts, Some(&rt_id), node_compat)?;

    let is_mjs = opts.module
        || opts
            .input
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("mjs"));

    let (unit_cwasm, main_lazy_program, script_sources, run_kind) = if is_mjs {
        let artifact =
            crate::units::compile_module_entry_with_options(&opts.input, js_opts)
                .with_context(|| format!("compiling ES module entry {}", opts.input.display()))?;
        let sources = parse_embedded_script_sources(&artifact.wasm);
        let cwasm = precompile_for_unikernel(&artifact.wasm, DEFAULT_GC_HEAP_BYTES)
            .context("precompiling ES module entry .cwasm")?;
        (cwasm, artifact.lazy_program, sources, "l0-esm")
    } else if opts.tiered || opts.lazy {
        ensure!(
            !is_ts,
            "--tiered and --lazy currently apply to JavaScript (.js) inputs"
        );
        let source = fs::read_to_string(&opts.input)
            .with_context(|| format!("reading {}", opts.input.display()))?;
        let mut lazy_opts = crate::lazy::LazyOptions::from_env()?;
        if opts.tiered {
            lazy_opts.tier_threshold = Some(opts.tier_threshold.unwrap_or(1000));
            lazy_opts.batch_bytes = 1;
        } else if let Some(t) = opts.tier_threshold {
            lazy_opts.tier_threshold = Some(t);
        } else {
            lazy_opts.tier_threshold = None;
        }
        let artifact = crate::units::compile_program_lazy(&source, js_opts, &lazy_opts)
            .context("compiling lazy/tiered script unit")?;
        let sources = parse_embedded_script_sources(&artifact.wasm);
        let cwasm = precompile_for_unikernel(&artifact.wasm, DEFAULT_GC_HEAP_BYTES)
            .context("precompiling lazy/tiered unit.cwasm")?;
        (
            cwasm,
            artifact.lazy_program,
            sources,
            if opts.tiered { "l0-tiered" } else { "l0-lazy" },
        )
    } else {
        let source = fs::read_to_string(&opts.input)
            .with_context(|| format!("reading {}", opts.input.display()))?;
        let (js, hints) = if is_ts {
            crate::checked_javascript_with_node_compat_and_hints(&source, false, node_compat)
                .with_context(|| format!("type-checking {}", opts.input.display()))?
        } else {
            (source, crate::TypeHints::default())
        };
        let compiled = on_large_stack(move || {
            crate::units::compile_script_with_hints(&js, js_opts, &hints)
        })
        .context("compiling --link runtime script unit")?;
        let artifact_wasm = compiled.wasm;
        let sources = parse_embedded_script_sources(&artifact_wasm);
        let cwasm = precompile_for_unikernel(&artifact_wasm, DEFAULT_GC_HEAP_BYTES)
            .context("precompiling unit.cwasm for unikernel")?;
        (
            cwasm,
            None,
            sources,
            if node_compat {
                "l0-node-compat"
            } else {
                "l0-es2025"
            },
        )
    };

    let kvm = offscript_unikernel_vmm::ring_backend::open_kvm().context("opening /dev/kvm")?;
    let t_setup = Instant::now();
    let mut vm = WarmVm::restore_from_layers(
        &kvm,
        &cache.kernel,
        &cache.l0_template,
        &[],
        Some(&unit_cwasm),
        fresh_rng_seed(),
        1,
    )
    .context("restoring L0 VM for ES2025+ script")?;
    vm.set_dynamic_backend(Some(Box::new(
        crate::unikernel_dynamic::OffscriptDynamicBackend::new(
            crate::unikernel_dynamic::DynamicBackendConfig {
                // The L0 runs the `--node-compat` runtime when `node_compat`.
                options: js_opts,
                gc_heap_initial_bytes: DEFAULT_GC_HEAP_BYTES,
                eval_tier0: opts.eval_tier0.unwrap_or(true),
                eval_tier_threshold: opts.tier_threshold.unwrap_or(1000),
                main_lazy_program,
                module_base_dir: opts.input.parent().map(Path::to_path_buf),
                ..Default::default()
            },
        ),
    )));
    let setup_us = t_setup.elapsed().as_micros() as u64;

    let wasi_cfg = build_wasi_config(
        opts,
        node_compat.then_some(opts.input.as_path()),
        None,
        script_sources,
    );
    let req = RunRequest {
        export_name: "wasi:cli/run@0.2.1#run",
        call_kind: CALL_OFFSCRIPT_RUN,
        gc_heap_initial_bytes: DEFAULT_GC_HEAP_BYTES,
        slot3_size_bytes: DEFAULT_SLOT3_SIZE,
        wasi: wasi_cfg.as_ref(),
        ..Default::default()
    };
    let report = vm
        .run_to_completion(&req)
        .context("executing ES2025+ script on L0 microVM")?;
    ensure!(
        report.status == STATUS_OK,
        "guest exited with status {} (code={}): {}",
        report.status,
        report.result_i32(),
        report.console
    );

    Ok(VmRunResult {
        stdout: report.console,
        kind: run_kind,
        setup_us,
        kvm_run_us: report.kvm_run_micros,
        dirty_kib: report.dirty_slot3_pages * 4,
        demand_pfs: report.demand_commits,
        exits: report.exits,
        trap_count: report.trap_count,
    })
}

// ---------------------------------------------------------------------------
// Deliverable 4: Live Multi-Tenant HTTP MicroVM Daemon (`offscript vm serve`)
// ---------------------------------------------------------------------------

#[cfg(any(feature = "http", test))]
mod affinity {
    /// Return the CPU IDs currently allowed by the process affinity mask (so we
    /// honor `taskset` / cgroup pinning and stay off reserved benchmark cores).
    pub(super) fn allowed_cpus() -> Vec<usize> {
        let mut cpus = Vec::new();
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_ZERO(&mut set);
            if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) == 0 {
                for cpu in 0..libc::CPU_SETSIZE as usize {
                    if libc::CPU_ISSET(cpu, &set) {
                        cpus.push(cpu);
                    }
                }
            }
        }
        cpus
    }

    pub(super) fn pin_current_thread(cpu: usize) {
        set_current_thread_cpus(&[cpu]);
    }

    pub(super) fn set_current_thread_cpus(cpus: &[usize]) {
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_ZERO(&mut set);
            for &cpu in cpus {
                libc::CPU_SET(cpu, &mut set);
            }
            let _ = libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
        }
    }
}

#[cfg(feature = "http")]
pub mod serve {
    use super::*;
    use super::affinity::{allowed_cpus, pin_current_thread};
    use offscript_unikernel_abi::{
        HTTP_EGRESS_BIN_MAGIC, HTTP_EGRESS_FLAG_IN_FLIGHT, HTTP_INGRESS_BIN_MAGIC,
        HTTP_INGRESS_PACKET_BATCH_MAGIC, HTTP_METHOD_CUSTOM, HTTP_METHOD_DELETE,
        HTTP_METHOD_GET, HTTP_METHOD_HEAD, HTTP_METHOD_OPTIONS, HTTP_METHOD_PATCH,
        HTTP_METHOD_POST, HTTP_METHOD_PUT, HTTP_REQ_FLAG_BINARY_BODY,
        HTTP_REQ_FLAG_HAS_HEADERS, HTTP_REQ_FLAG_HAS_TEXT_BODY, HTTP_REQ_FLAG_LAZY,
        HTTP_REQ_FLAG_TEXT_ASCII, SLOT2_INGRESS_MAX_LEN,
    };
    use offscript_unikernel_vmm::host_capabilities::{FetchResponseSpec, OutboundFetchRequest};
    use offscript_unikernel_vmm::snapshot::{GcTelemetry, HttpStep, HttpStreamEvent, HttpTurn, Slot1Target};
    use bytes::Bytes;
    use http_body_util::combinators::BoxBody;
    use http_body_util::{BodyExt, Full};
    use hyper::body::{Frame, Incoming};
    use hyper::header::{HeaderName, HeaderValue};
    use hyper::service::service_fn;
    use hyper::{Request, Response, StatusCode};
    use hyper_util::rt::TokioIo;
    use std::cell::{Cell, OnceCell, RefCell};
    use std::collections::VecDeque;
    use std::convert::Infallible;
    use std::net::SocketAddr;
    use std::rc::Rc;
    use std::thread::JoinHandle as ThreadHandle;
    use tokio::sync::{Notify, mpsc, oneshot, watch};

    /// Cap HTTP request bodies at Slot 2's ingress window (`SLOT2_INGRESS_MAX_LEN`,
    /// 1 MiB - 4 KiB); the encoded request (head + body) is checked again below.
    pub(crate) const MAX_HTTP_BODY_BYTES: usize = SLOT2_INGRESS_MAX_LEN as usize;
    /// Body chunks buffered between a streaming microVM turn and its client.
    /// A slow client back-pressures the turn instead of growing host memory.
    pub(crate) const STREAM_CHANNEL_CHUNKS: usize = 8;
    /// Outbound `fetch()` responses must fit the 1 MiB Slot 2 response window.
    pub(crate) const MAX_FETCH_RESPONSE_BYTES: usize = 1 << 20;
    /// Ingress scratch capacity used by classic `M` batch framing tests.
    #[cfg(test)]
    const SCRATCH_RETAIN_BYTES: usize = 64 << 10;
    /// Most requests one batch turn runs (`docs/vm-serve-request-batching.md`).
    const BATCH_MAX_REQUESTS: usize = 32;
    /// Largest `M` ingress used by classic `M` batch framing tests.
    #[cfg(test)]
    const BATCH_MAX_INGRESS: usize = SCRATCH_RETAIN_BYTES;
    /// Largest `\0FSQ` binary batch written straight into Slot 2 (well inside
    /// Slot 2's 1 MiB ingress window).
    const BIN_BATCH_MAX_INGRESS: usize = 128 << 10;
    /// Turns a worker runs one request at a time after a batch turn waited on
    /// an outbound `fetch()` (which holds up the replies it already settled).
    const BATCH_FETCH_BACKOFF_TURNS: u32 = 256;
    /// Header line of the epilogue's classic batch reply.
    #[cfg(test)]
    const BATCH_REPLY_HEADER: &[u8] = b"x-offscript-batch\t";

    pub(crate) type HttpBody = BoxBody<Bytes, std::io::Error>;

    pub(crate) fn full_body(bytes: impl Into<Bytes>) -> HttpBody {
        Full::new(bytes.into()).map_err(|never| match never {}).boxed()
    }

    /// Live response body fed by a streaming turn over a bounded channel.
    struct ChannelBody {
        rx: mpsc::Receiver<std::io::Result<Bytes>>,
    }

    impl hyper::body::Body for ChannelBody {
        type Data = Bytes;
        type Error = std::io::Error;

        fn poll_frame(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<std::result::Result<Frame<Bytes>, std::io::Error>>> {
            self.rx.poll_recv(cx).map(|item| item.map(|chunk| chunk.map(Frame::data)))
        }
    }
    const DEFAULT_LISTEN_BACKLOG: usize = 1024;

    #[derive(Debug, Copy, Clone, Default)]
    struct GcRuntimeConfig {
        target_heap_bytes: u64,
        nursery_bytes: u32,
        opt_flags: u32,
    }

    #[derive(Debug, Clone)]
    pub struct VmServeOptions {
        pub input: PathBuf,
        pub listen: SocketAddr,
        pub workers: usize,
        pub stateless_reset: bool,
        pub whole_program: bool,
        /// A/B only: disable `unikernel_fixed_linear_memory` (load linear
        /// memory 0 base from `vmctx` instead of constant `0x0200_0000_0000`).
        pub legacy_linear_memory: bool,
        pub mode_js: bool,
        pub cache_dir: Option<PathBuf>,
        pub unikernel_elf: Option<PathBuf>,
        /// Accept backlog of each worker's `SO_REUSEPORT` listener (at least 128).
        pub queue_capacity: usize,
        /// Accepted for compatibility and ignored: each worker runs its vCPU on
        /// its own I/O thread, so no request ring producer exists to spin.
        pub spsc_spin_us: u32,
        /// Epoch-bump + surgical `RESET_DIRTY` mode (`--epoch-reset [N|auto]`):
        /// `None` = disabled, `Some(0)` = adaptive watermark reset,
        /// `Some(k)` = reset after at most `k` requests or watermark/fallback GC.
        pub epoch_reset: Option<u64>,
        /// Optional target GC heap capacity in MiB (`--gc-heap-mib N`).
        pub gc_heap_mib: Option<u64>,
        /// Optional generational nursery ceiling in bytes (`--gc-nursery-mib N|full`).
        pub gc_nursery_bytes: Option<u32>,
        /// Run proactive turn-boundary minor GC when the Wasm stack is empty
        /// (`None` = auto: on for stateful serving with `>= 8 MiB` GC heap, off for
        /// `--stateless-reset` and `--epoch-reset`).
        pub turn_boundary_gc: Option<bool>,
        /// Compact `$init` garbage before L1 capture (`None` = auto: on for `vm serve`).
        pub compact_before_l1: Option<bool>,
        /// Pre-commit 2 MiB GC heap guest PDEs into L1 (`None` = auto: on for `--epoch-reset`).
        pub precommit_l1_nursery: Option<bool>,
    }

    impl Default for VmServeOptions {
        fn default() -> Self {
            Self {
                input: PathBuf::new(),
                listen: ([127, 0, 0, 1], 8000).into(),
                workers: 1,
                stateless_reset: false,
                whole_program: false,
                legacy_linear_memory: false,
                mode_js: false,
                cache_dir: None,
                unikernel_elf: None,
                queue_capacity: DEFAULT_LISTEN_BACKLOG,
                spsc_spin_us: 0,
                epoch_reset: None,
                gc_heap_mib: None,
                gc_nursery_bytes: None,
                turn_boundary_gc: None,
                compact_before_l1: None,
                precommit_l1_nursery: None,
            }
        }
    }

    impl VmServeOptions {
        fn resolved_gc_config(&self) -> GcRuntimeConfig {
            let epoch_active = !self.stateless_reset && self.epoch_reset.is_some();
            let target_heap_bytes = match self.gc_heap_mib {
                Some(mib) => mib.saturating_mul(1 << 20),
                None if self.stateless_reset => 0,
                None if epoch_active => 16 << 20,
                // Default stateful `vm serve` reserves a 24 MiB lazy GC heap
                // (backed by sparse zero pages; only the active working nursery
                // is faulted) so turn-boundary minor GC eliminates full GCs
                // without inflating idle or peak RSS.
                None => 24 << 20,
            };
            let turn_gc = match self.turn_boundary_gc {
                Some(v) => v && !self.stateless_reset && !epoch_active,
                None => !self.stateless_reset && !epoch_active && target_heap_bytes >= (8 << 20),
            };
            let nursery_bytes = match self.gc_nursery_bytes {
                Some(b) => b,
                None if epoch_active => u32::MAX,
                None if turn_gc && target_heap_bytes >= (8 << 20) => {
                    let half = (target_heap_bytes / 2).min(u32::MAX as u64) as u32;
                    half.saturating_sub(1 << 20).max(2 << 20)
                }
                None => 0,
            };
            let mut opt_flags = 0u32;
            if self.compact_before_l1.unwrap_or(true) {
                opt_flags |= offscript_unikernel_abi::GC_OPT_COMPACT_BEFORE_L1;
            }
            if self.precommit_l1_nursery.unwrap_or(epoch_active) && target_heap_bytes != 0 {
                opt_flags |= offscript_unikernel_abi::GC_OPT_PRECOMMIT_L1_NURSERY;
            }
            if turn_gc {
                opt_flags |= offscript_unikernel_abi::GC_OPT_TURN_BOUNDARY_MINOR;
            }
            GcRuntimeConfig {
                target_heap_bytes,
                nursery_bytes,
                opt_flags,
            }
        }
    }

    #[derive(Debug, Clone, Default, Serialize)]
    pub struct VmServerStats {
        pub requests: u64,
        pub errors: u64,
        pub total_kvm_run_us: u64,
        pub total_reset_us: u64,
        pub total_exits: u64,
        pub resets: u64,
        /// Turns that ran two or more queued requests (`M` ingress).
        pub batches: u64,
        /// Requests answered by those turns (including one each batch left
        /// in flight and finished in a follow-up turn).
        pub batched_requests: u64,
        /// Cumulative guest minor GC collections observed across all workers.
        pub gc_minors: u64,
        /// Cumulative guest full mark-compact GC collections observed across all workers.
        pub gc_fulls: u64,
        /// Epoch resets triggered because a huge turn ran fallback tracing GC.
        pub fallback_gc_resets: u64,
        pub workers: usize,
        pub stateless_reset: bool,
        /// Whether workers served over the `0-VMEXIT` SPSC ring (never: workers
        /// run their vCPU in-thread).
        pub spsc: bool,
    }

    /// One worker's counters, on its own cache lines (only that worker writes).
    #[derive(Default)]
    #[repr(align(128))]
    struct WorkerCounters {
        requests: AtomicU64,
        errors: AtomicU64,
        total_kvm_run_us: AtomicU64,
        total_reset_us: AtomicU64,
        total_exits: AtomicU64,
        resets: AtomicU64,
        batches: AtomicU64,
        batched_requests: AtomicU64,
        gc_minors: AtomicU64,
        gc_fulls: AtomicU64,
        fallback_gc_resets: AtomicU64,
    }

    struct VmCounters(Box<[WorkerCounters]>);

    impl VmCounters {
        fn new(workers: usize) -> Self {
            Self((0..workers).map(|_| WorkerCounters::default()).collect())
        }

        fn snapshot(&self, workers: usize, stateless_reset: bool) -> VmServerStats {
            let sum = |f: fn(&WorkerCounters) -> &AtomicU64| {
                self.0.iter().map(|c| f(c).load(Ordering::Relaxed)).sum::<u64>()
            };
            VmServerStats {
                requests: sum(|c| &c.requests),
                errors: sum(|c| &c.errors),
                total_kvm_run_us: sum(|c| &c.total_kvm_run_us),
                total_reset_us: sum(|c| &c.total_reset_us),
                total_exits: sum(|c| &c.total_exits),
                resets: sum(|c| &c.resets),
                batches: sum(|c| &c.batches),
                batched_requests: sum(|c| &c.batched_requests),
                gc_minors: sum(|c| &c.gc_minors),
                gc_fulls: sum(|c| &c.gc_fulls),
                fallback_gc_resets: sum(|c| &c.fallback_gc_resets),
                workers,
                stateless_reset,
                spsc: false,
            }
        }
    }

    #[inline]
    fn bump(counter: &AtomicU64, by: u64) {
        // Only the owning worker writes: a plain load + store, no locked RMW.
        counter.store(counter.load(Ordering::Relaxed).wrapping_add(by), Ordering::Relaxed);
    }

    type Chunk = std::io::Result<Bytes>;

    /// Head and body of a byte response the guest started but the host has
    /// not answered yet.
    struct Staged {
        status: u16,
        headers: Vec<u8>,
        body: Vec<u8>,
        eof: bool,
        failed: bool,
    }

    /// A request turn's byte response (a flat reply stays in the
    /// [`HttpTurn`]). The guest pauses after each stream descriptor
    /// so the host can answer: a body that ends within the step that started
    /// it (`B` egress, short streams) goes out whole with `content-length`;
    /// anything else commits a chunked stream, whose chunks are flushed
    /// between steps (the guest may sleep on a timer in the next one).
    #[derive(Default)]
    struct Output {
        staged: Option<Staged>,
        body: Option<mpsc::Sender<Chunk>>,
        /// At most the current descriptor's chunks (a body and possibly an
        /// error); allocated only when the channel is full.
        pending: Vec<(mpsc::Sender<Chunk>, Chunk)>,
    }

    impl Output {
        fn send(&mut self, chunk: Chunk) {
            if let Some(tx) = &self.body {
                // Never let a concurrently freed channel slot reorder chunks.
                if !self.pending.is_empty() {
                    self.pending.push((tx.clone(), chunk));
                    return;
                }
                match tx.try_send(chunk) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Closed(_)) => self.body = None,
                    Err(mpsc::error::TrySendError::Full(chunk)) => self.pending.push((tx.clone(), chunk)),
                }
            }
        }

        /// Always `false`: pause the turn ([`HttpStep::Backpressure`]) after
        /// this descriptor. (`B` egress events arrive with `HttpStep::Done`,
        /// which ignores the result.)
        fn event(&mut self, ev: HttpStreamEvent<'_>) -> bool {
            match ev {
                HttpStreamEvent::Buffered(_) => unreachable!("flat response stays in HttpTurn"),
                HttpStreamEvent::Head { status, headers } => {
                    if self.staged.is_none() && self.body.is_none() {
                        self.staged = Some(Staged {
                            status,
                            headers: headers.to_vec(),
                            body: Vec::new(),
                            eof: false,
                            failed: false,
                        });
                    }
                }
                HttpStreamEvent::Body(b) => match &mut self.staged {
                    Some(staged) => staged.body.extend_from_slice(b),
                    None if self.body.is_some() => self.send(Ok(Bytes::copy_from_slice(b))),
                    None => {}
                },
                HttpStreamEvent::Eof => match &mut self.staged {
                    Some(staged) => staged.eof = true,
                    None => self.body = None,
                },
                HttpStreamEvent::Error => match &mut self.staged {
                    Some(staged) => staged.failed = true,
                    None => {
                        self.send(Err(std::io::Error::other("microVM response body failed")));
                        self.body = None;
                    }
                },
            }
            false
        }

        /// Answer a staged response: whole when its body ended, otherwise a
        /// stream fed by the rest of the turn.
        fn answer(&mut self, staged: Staged) -> Response<HttpBody> {
            if staged.eof && !staged.failed {
                return response_with_body(staged.status, &staged.headers, full_body(staged.body));
            }
            let (tx, rx) = mpsc::channel(STREAM_CHANNEL_CHUNKS);
            if !staged.body.is_empty() {
                let _ = tx.try_send(Ok(Bytes::from(staged.body)));
            }
            if staged.failed {
                let _ = tx.try_send(Err(std::io::Error::other("microVM response body failed")));
            } else if !staged.eof {
                self.body = Some(tx);
            }
            response_with_body(staged.status, &staged.headers, ChannelBody { rx }.boxed())
        }
    }

    /// Guest time and the VM exits that returned to the serve loop (one per
    /// settled turn, plus one per `fetch()` or back-pressure wait).
    #[derive(Default, Clone, Copy)]
    struct TurnStats {
        vm_us: u64,
        exits: u64,
    }

    enum Resume {
        Begin,
        Fetch(u64, Option<FetchResponseSpec>),
        Stream,
    }

    /// One `vm-worker-N` thread's state: its warm microVM, run inline by the
    /// request futures of this thread's connections.
    struct Worker {
        vm: RefCell<WarmVm>,
        /// A turn holds the VM (across a `fetch()` wait or a streamed body).
        /// One FIFO permit: a waiting request is not overtaken by one that
        /// arrives while the VM is being handed over.
        turn: Arc<tokio::sync::Semaphore>,
        template: Arc<MaterializedSnapshot>,
        handler_kind: HandlerKind,
        variant_http: bool,
        stateless_reset: bool,
        /// Epoch-bump + surgical `RESET_DIRTY` mode (`None` = disabled,
        /// `Some(0)` = adaptive watermark, `Some(k)` = at most `k` reqs/epoch).
        epoch_reset: Option<u64>,
        /// Baseline GC collection counts baked into `L1` (from pre-L1 compaction).
        l1_gc_minors: u32,
        l1_gc_fulls: u32,
        /// Requests served since the start of the current epoch.
        epoch_requests: Cell<u64>,
        /// Last observed guest GC counts in the current epoch (for delta accounting).
        epoch_last_minors: Cell<u32>,
        epoch_last_fulls: Cell<u32>,
        counters: Arc<VmCounters>,
        index: usize,
        /// Outbound `fetch()` client, created on first use on this thread.
        client: OnceCell<reqwest::Client>,
        /// HTTP handlers on a stateful VM queue their requests for this
        /// worker's [`batch_runner`], which runs every request that is ready
        /// when the VM frees up in one turn. Other workers run each request
        /// inline in its connection's future.
        batching: bool,
        queue: RefCell<VecDeque<Queued>>,
        queued: Notify,
        /// Turns left to run one request at a time.
        batch_backoff: Cell<u32>,
        /// The runner's last turn took two or more requests: it yields once
        /// before the next, to gather the requests the I/O driver has ready.
        batch_hot: Cell<bool>,
        /// Open connections. With one, nothing can batch (an HTTP/1.1
        /// connection has one request in flight), so requests skip the queue.
        connections: Cell<u32>,
    }

    /// A request waiting for its worker's batch runner.
    struct Queued {
        parts: hyper::http::request::Parts,
        body: Bytes,
        reply: oneshot::Sender<Response<HttpBody>>,
    }

    /// Exclusive use of a worker's VM for one turn; released on drop.
    struct VmLease(#[allow(dead_code)] tokio::sync::OwnedSemaphorePermit);

    impl Worker {
        fn counters(&self) -> &WorkerCounters {
            &self.counters.0[self.index]
        }

        async fn lease(&self) -> VmLease {
            VmLease(self.turn.clone().acquire_owned().await.expect("the turn semaphore is never closed"))
        }

        /// Run the VM until the turn completes or waits; `stats` counts the
        /// time spent in the guest and the exits that reach this loop.
        fn step(&self, turn: &mut HttpTurn, out: &mut Output, resume: Resume, stats: &mut TurnStats) -> Result<HttpStep> {
            self.step_with(turn, &mut |ev| out.event(ev), resume, stats)
        }

        /// [`Self::step`] delivering stream events to `on_event` (`false`
        /// pauses the turn after the current descriptor).
        fn step_with(
            &self,
            turn: &mut HttpTurn,
            on_event: &mut dyn FnMut(HttpStreamEvent<'_>) -> bool,
            resume: Resume,
            stats: &mut TurnStats,
        ) -> Result<HttpStep> {
            let t0 = Instant::now();
            let mut vm = self.vm.borrow_mut();
            let step = match resume {
                Resume::Begin | Resume::Stream => Ok(()),
                Resume::Fetch(id, reply) => vm.resume_http_fetch(id, reply.as_ref()),
            }
            .and_then(|()| vm.step_http(turn, on_event));
            stats.vm_us += t0.elapsed().as_micros() as u64;
            stats.exits += 1;
            step
        }

        /// Record guest GC deltas since the previous turn and return the
        /// latest [`GcTelemetry`] snapshot.
        fn record_gc_deltas(&self) -> GcTelemetry {
            let gc = self.vm.borrow().gc_telemetry();
            let c = self.counters();
            let d_min = gc.minor_collections.saturating_sub(self.epoch_last_minors.get());
            let d_full = gc.full_collections.saturating_sub(self.epoch_last_fulls.get());
            if d_min > 0 {
                bump(&c.gc_minors, u64::from(d_min));
                self.epoch_last_minors.set(gc.minor_collections);
            }
            if d_full > 0 {
                bump(&c.gc_fulls, u64::from(d_full));
                self.epoch_last_fulls.set(gc.full_collections);
            }
            gc
        }

        /// Update current epoch request count and decide whether an epoch
        /// `RESET_DIRTY` is due (request cap, fallback tracing GC, or bump
        /// nursery watermark).
        fn epoch_reset_due(&self, added_requests: u64, gc: GcTelemetry) -> (bool, bool) {
            let Some(max_reqs) = self.epoch_reset else {
                return (false, false);
            };
            let reqs = self.epoch_requests.get().saturating_add(added_requests);
            self.epoch_requests.set(reqs);
            let fallback_gc =
                gc.minor_collections > self.l1_gc_minors || gc.full_collections > self.l1_gc_fulls;
            if fallback_gc {
                return (true, true);
            }
            if max_reqs > 0 && reqs >= max_reqs {
                return (true, false);
            }
            if gc.nursery_capacity > 0 {
                let remaining = gc.nursery_capacity.saturating_sub(gc.nursery_used);
                // Keep enough headroom for a full 32-request SSR batch (~4.3 MiB)
                // plus lazy request-init variance when the bump arena is generously
                // sized, or 1/3 of smaller arenas.
                let headroom = if gc.nursery_capacity >= (10 << 20) {
                    5 << 20
                } else if gc.nursery_capacity >= (8 << 20) {
                    (4 << 20) + (512 << 10)
                } else {
                    gc.nursery_capacity / 3
                };
                if remaining < headroom {
                    return (true, false);
                }
            }
            (false, false)
        }

        /// Reset the worker's microVM to its clean `L1` template and reset
        /// per-epoch bookkeeping.
        fn perform_reset(&self, count_as_reset: bool, fallback_gc: bool) {
            let t_rst = Instant::now();
            let _ = self
                .vm
                .borrow_mut()
                .reset_to_template(&self.template, fresh_rng_seed());
            self.epoch_requests.set(0);
            self.epoch_last_minors.set(self.l1_gc_minors);
            self.epoch_last_fulls.set(self.l1_gc_fulls);
            if count_as_reset {
                let c = self.counters();
                bump(&c.total_reset_us, t_rst.elapsed().as_micros() as u64);
                bump(&c.resets, 1);
                if fallback_gc {
                    bump(&c.fallback_gc_resets, 1);
                }
            }
        }

        /// Count a finished turn and rewind the VM when it failed or runs
        /// stateless / reached its epoch boundary. Called once the reply has gone out.
        fn finish(&self, stats: TurnStats, failed: bool) {
            let c = self.counters();
            bump(&c.requests, 1);
            bump(&c.total_kvm_run_us, stats.vm_us);
            bump(&c.total_exits, stats.exits);
            let gc = self.record_gc_deltas();
            if failed {
                bump(&c.errors, 1);
                self.perform_reset(false, false);
                return;
            }
            if self.stateless_reset {
                self.perform_reset(true, false);
                return;
            }
            let (due, fallback_gc) = self.epoch_reset_due(1, gc);
            if due {
                self.perform_reset(true, fallback_gc);
            }
        }

        /// Count a batch turn that answered `served` requests itself. A
        /// failed one (`served == 0`) rewinds the VM to its template.
        /// Returns `(reset_due, fallback_gc)` when `in_flight == false` and an
        /// epoch reset should run after replies are sent.
        fn finish_batch(
            &self,
            stats: TurnStats,
            served: u64,
            in_flight: bool,
            failed: bool,
        ) -> (bool, bool) {
            let c = self.counters();
            bump(&c.total_kvm_run_us, stats.vm_us);
            bump(&c.total_exits, stats.exits);
            let gc = self.record_gc_deltas();
            if failed {
                bump(&c.errors, 1);
                self.perform_reset(false, false);
                return (false, false);
            }
            bump(&c.requests, served);
            bump(&c.batches, 1);
            bump(&c.batched_requests, served + u64::from(in_flight));
            if in_flight {
                // Defer epoch reset until the in-flight request completes; still
                // count the settled requests toward the current epoch.
                if self.epoch_reset.is_some() {
                    self.epoch_requests.set(self.epoch_requests.get().saturating_add(served));
                }
                return (false, false);
            }
            self.epoch_reset_due(served, gc)
        }

        /// Queued requests for the next turn, oldest first: one, or up to
        /// [`BATCH_MAX_REQUESTS`] while batch turns are on. Requests whose
        /// client went away are dropped.
        fn take_queued(&self, out: &mut Vec<Queued>) {
            let backoff = self.batch_backoff.get();
            let mut max = if backoff > 0 {
                self.batch_backoff.set(backoff.saturating_sub(1));
                1
            } else {
                BATCH_MAX_REQUESTS
            };
            if let Some(limit) = self.epoch_reset
                && limit > 0
            {
                let rem = limit.saturating_sub(self.epoch_requests.get()).max(1);
                max = max.min(rem as usize);
            }
            let mut queue = self.queue.borrow_mut();
            while out.len() < max {
                let Some(q) = queue.pop_front() else { break };
                if !q.reply.is_closed() {
                    out.push(q);
                }
            }
        }

        /// Put `rest` back at the head of the queue, in order.
        fn requeue_front(&self, rest: impl DoubleEndedIterator<Item = Queued>) {
            let mut queue = self.queue.borrow_mut();
            for q in rest.rev() {
                queue.push_front(q);
            }
        }

        /// Host side of guest outbound `fetch()` (`HC_YIELD_ASYNC`), awaited on
        /// this worker's runtime while the turn holds the VM.
        async fn fetch(&self, req: OutboundFetchRequest) -> Option<FetchResponseSpec> {
            let method = reqwest::Method::from_bytes(req.method.as_bytes()).ok()?;
            let client = self.client.get_or_init(reqwest::Client::new).clone();
            let mut builder = client
                .request(method, &req.url)
                .timeout(std::time::Duration::from_secs(30));
            for (k, v) in &req.headers {
                builder = builder.header(k.as_str(), v.as_str());
            }
            if let Some(body) = req.body {
                builder = builder.body(body);
            }
            let requested = req.url;
            let resp = builder.send().await.ok()?;
            if resp.content_length().is_some_and(|n| n > MAX_FETCH_RESPONSE_BYTES as u64) {
                return None;
            }
            let status = resp.status();
            let url = resp.url().to_string();
            let headers = resp
                .headers()
                .iter()
                .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
                .collect();
            let body = resp.bytes().await.ok()?;
            (body.len() <= MAX_FETCH_RESPONSE_BYTES).then(|| FetchResponseSpec {
                status: status.as_u16(),
                status_text: status.canonical_reason().unwrap_or("").to_owned(),
                redirected: url != requested,
                url: Some(url),
                headers,
                body: Some(body.to_vec()),
            })
        }
    }

    /// Run a posted request's turn on this thread. A settled reply (the
    /// common case) is returned straight from the turn's buffer with no
    /// thread hop, channel or task. A turn that waits on `fetch()` before
    /// committing a head awaits it here; once a streamed head is committed,
    /// the rest of the turn continues in a local task while the head goes out.
    async fn run_turn(worker: &Rc<Worker>, lease: VmLease) -> Response<HttpBody> {
        let mut turn = HttpTurn::default();
        let mut out = Output::default();
        let mut stats = TurnStats::default();
        let mut resume = Resume::Begin;
        loop {
            let step = worker.step(&mut turn, &mut out, resume, &mut stats);
            if let Some(staged) = out.staged.take() {
                // The guest started a byte response: answer now and finish
                // the body (and any later `fetch()` waits) in a local task.
                let response = out.answer(staged);
                if out.body.is_none() && matches!(step, Ok(HttpStep::Done)) {
                    finish_turn(worker, stats, lease);
                } else {
                    tokio::task::spawn_local(continue_turn(worker.clone(), lease, turn, out, step, stats));
                }
                return response;
            }
            match step {
                Ok(HttpStep::Done) => {
                    let response = if turn.slot4_binary() {
                        let vm = worker.vm.borrow();
                        let buf = vm.slot4_slice(turn.slot4_len());
                        decode_fsb1_single(buf).unwrap_or_else(|| {
                            plain_response(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "malformed binary HTTP response frame from microVM",
                            )
                        })
                    } else if turn.slot4_len() > 0 {
                        let bytes = {
                            let vm = worker.vm.borrow();
                            Bytes::copy_from_slice(vm.slot4_slice(turn.slot4_len()))
                        };
                        decode_http_response(bytes, worker.handler_kind)
                    } else {
                        let bytes = std::mem::take(&mut turn).into_response().unwrap_or_default();
                        decode_http_response(Bytes::from(bytes), worker.handler_kind)
                    };
                    finish_turn(worker, stats, lease);
                    return response;
                }
                Ok(HttpStep::Fetch(req)) => {
                    let id = req.fetch_id;
                    resume = Resume::Fetch(id, worker.fetch(req).await);
                }
                // A descriptor before any head: keep going.
                Ok(HttpStep::Backpressure) => resume = Resume::Stream,
                Ok(HttpStep::Storage(_)) => {
                    worker.finish(stats, true);
                    drop(lease);
                    return plain_response(StatusCode::INTERNAL_SERVER_ERROR, NO_STORAGE);
                }
                Err(e) => {
                    worker.finish(stats, true);
                    drop(lease);
                    return plain_response(StatusCode::INTERNAL_SERVER_ERROR, format!("microVM error: {e:#}"));
                }
            }
        }
    }

    /// Count a turn whose reply is complete. A stateless or epoch-reset worker
    /// rewinds once the reply is on its way (the lease holds the VM until then).
    fn finish_turn(worker: &Rc<Worker>, stats: TurnStats, lease: VmLease) {
        if worker.stateless_reset || worker.epoch_reset.is_some() {
            let w = worker.clone();
            tokio::task::spawn_local(async move {
                w.finish(stats, false);
                drop(lease);
            });
        } else {
            worker.finish(stats, false);
            drop(lease);
        }
    }

    const NO_STORAGE: &str = "microVM storage I/O is unavailable in vm serve";

    /// The rest of a streamed turn: deliver buffered chunks (the client's
    /// reads back-pressure the guest), serve `fetch()` waits, then count the
    /// turn and release the VM.
    async fn continue_turn(
        worker: Rc<Worker>,
        lease: VmLease,
        mut turn: HttpTurn,
        mut out: Output,
        mut next: Result<HttpStep>,
        mut stats: TurnStats,
    ) {
        let failed = loop {
            for (tx, chunk) in std::mem::take(&mut out.pending) {
                let _ = tx.send(chunk).await;
            }
            let resume = match next {
                Ok(HttpStep::Done) => break false,
                Ok(HttpStep::Backpressure) => {
                    // Let the connection flush this descriptor's chunks
                    // before the guest runs (and maybe sleeps) again.
                    tokio::task::yield_now().await;
                    Resume::Stream
                }
                Ok(HttpStep::Fetch(req)) => {
                    let id = req.fetch_id;
                    Resume::Fetch(id, worker.fetch(req).await)
                }
                Ok(HttpStep::Storage(_)) => {
                    next = Err(anyhow::anyhow!(NO_STORAGE));
                    continue;
                }
                Err(e) => {
                    if let Some(tx) = out.body.take() {
                        let _ = tx.send(Err(std::io::Error::other(format!("microVM error: {e:#}")))).await;
                    }
                    break true;
                }
            };
            next = worker.step(&mut turn, &mut out, resume, &mut stats);
        };
        // Close the body before a stateless reset so the client is not held up.
        out.body = None;
        worker.finish(stats, failed);
        drop(lease);
    }

    /// Encode one request in the flat bridge framing (see `VM_HTTP_EPILOGUE`):
    /// `L|E` + `METHOD\tURL\n` + `name\tvalue\n`* + `\n` + body. Hyper rejects
    /// CR/LF in targets and header values, and header names contain no tabs.
    pub(crate) fn encode_http_ingress(
        method: &str,
        host: &str,
        path_and_query: &str,
        headers: &hyper::HeaderMap,
        body: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        encode_http_ingress_into(&mut out, method, host, path_and_query, headers, body);
        out
    }

    /// [`encode_http_ingress`] appended to `out` (a reused buffer).
    pub(crate) fn encode_http_ingress_into(
        out: &mut Vec<u8>,
        method: &str,
        host: &str,
        path_and_query: &str,
        headers: &hyper::HeaderMap,
        body: &[u8],
    ) {
        out.reserve(16 + method.len() + host.len() + path_and_query.len() + headers.len() * 32 + body.len());
        // Non-ASCII bodies (binary or UTF-8) cross as raw bytes: `B` + `u32`
        // head length + head + body, one bulk copy into an `ArrayBuffer`.
        let binary = !body.is_ascii();
        let start = out.len();
        if binary {
            out.push(offscript_unikernel_abi::HTTP_INGRESS_PREFIX_BINARY);
            out.extend_from_slice(&[0; 4]);
        } else {
            let lazy = is_verbatim_method(method) && is_canonical_http_url(host, path_and_query);
            out.push(if lazy { b'L' } else { b'E' });
        }
        out.extend_from_slice(method.as_bytes());
        out.extend_from_slice(b"\thttp://");
        out.extend_from_slice(host.as_bytes());
        out.extend_from_slice(path_and_query.as_bytes());
        out.push(b'\n');
        for (k, v) in headers.iter() {
            if let Ok(val) = v.to_str() {
                out.extend_from_slice(k.as_str().as_bytes());
                out.push(b'\t');
                out.extend_from_slice(val.as_bytes());
                out.push(b'\n');
            }
        }
        out.push(b'\n');
        if binary {
            let head_len = (out.len() - start - 5) as u32;
            out[start + 1..start + 5].copy_from_slice(&head_len.to_le_bytes());
        }
        out.extend_from_slice(body);
    }

    /// Methods `new Request` keeps byte-for-byte (not forbidden, and already
    /// uppercase when they are one of the names it normalizes).
    fn is_verbatim_method(m: &str) -> bool {
        const NORMALIZED: [&str; 6] = ["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"];
        const FORBIDDEN: [&str; 3] = ["CONNECT", "TRACE", "TRACK"];
        if FORBIDDEN.iter().any(|f| m.eq_ignore_ascii_case(f)) {
            return false;
        }
        match NORMALIZED.iter().find(|n| m.eq_ignore_ascii_case(n)) {
            Some(n) => m == *n,
            None => !m.is_empty(),
        }
    }

    /// Conservative check that `http://{host}{path_and_query}` is already the
    /// WHATWG URL serialization of itself (lowercase ASCII domain or canonical
    /// IPv4, canonical non-default port, no dot segments, and only bytes the
    /// path/query states keep verbatim). `false` only disables the lazy path.
    fn is_canonical_http_url(host: &str, path_and_query: &str) -> bool {
        let (name, port) = match host.rsplit_once(':') {
            Some((n, p)) => (n, Some(p)),
            None => (host, None),
        };
        if let Some(p) = port {
            let ok = !p.is_empty()
                && p.len() <= 5
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p == "0" || !p.starts_with('0'))
                && p.parse::<u32>().is_ok_and(|n| n <= 65535 && n != 80);
            if !ok {
                return false;
            }
        }
        if name.is_empty() {
            return false;
        }
        let label_ok = |l: &str| {
            !l.is_empty()
                && !l.starts_with("xn--")
                && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if !name.split('.').all(label_ok) {
            return false;
        }
        let last = name.rsplit('.').next().unwrap_or(name);
        if last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x") {
            // Numeric hosts are IPv4-parsed: accept only canonical dotted quads.
            let octet = |l: &str| {
                l.bytes().all(|b| b.is_ascii_digit())
                    && (l == "0" || !l.starts_with('0'))
                    && l.parse::<u32>().is_ok_and(|n| n <= 255)
            };
            if name.split('.').count() != 4 || !name.split('.').all(octet) {
                return false;
            }
        }

        let (path, query) = match path_and_query.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (path_and_query, None),
        };
        if !path.starts_with('/') {
            return false;
        }
        let path_ok = path.bytes().all(|b| {
            b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/%".contains(&b)
        });
        if !path_ok || path.split('/').any(is_dot_segment) {
            return false;
        }
        query.is_none_or(|q| {
            q.bytes()
                .all(|b| (0x21..=0x7e).contains(&b) && !b"\"#<>'".contains(&b))
        })
    }

    fn is_dot_segment(seg: &str) -> bool {
        let s = seg.as_bytes();
        let dot = |b: &[u8]| b == b"." || b.eq_ignore_ascii_case(b"%2e");
        match s.len() {
            1 | 3 => dot(s),
            2 => s == b"..",
            4 => (dot(&s[..1]) && dot(&s[1..])) || (dot(&s[..3]) && dot(&s[3..])),
            6 => dot(&s[..3]) && dot(&s[3..]),
            _ => false,
        }
    }

    /// Decode the guest's flat `STATUS\n` + `name\tvalue\n`* + `\n` + body
    /// reply. The body is a zero-copy slice of the turn's buffer.
    fn decode_http_response(raw: Bytes, handler_kind: HandlerKind) -> Response<HttpBody> {
        if handler_kind == HandlerKind::Http
            && let Some(nl) = raw.iter().position(|&b| b == b'\n')
            && let Some(code) = std::str::from_utf8(&raw[..nl]).ok().and_then(|s| s.parse::<u16>().ok())
            && let Ok(status) = StatusCode::from_u16(code)
        {
            let mut headers = hyper::HeaderMap::new();
            let mut pos = nl + 1;
            loop {
                let rest = &raw[pos..];
                let Some(eol) = rest.iter().position(|&b| b == b'\n') else {
                    pos = raw.len();
                    break;
                };
                pos += eol + 1;
                if eol == 0 {
                    break;
                }
                let line = &rest[..eol];
                if let Some(tab) = line.iter().position(|&b| b == b'\t')
                    && let (Ok(name), Ok(val)) =
                        (HeaderName::from_bytes(&line[..tab]), HeaderValue::from_bytes(&line[tab + 1..]))
                {
                    headers.append(name, val);
                }
            }
            let mut resp = Response::new(full_body(raw.slice(pos..)));
            *resp.status_mut() = status;
            *resp.headers_mut() = headers;
            return resp;
        }
        let mut resp = Response::new(full_body(raw));
        resp.headers_mut()
            .insert(hyper::header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
        resp
    }

    /// Response whose head the guest committed; the body arrives live.
    pub(crate) fn streamed_response(
        status: u16,
        headers: &[u8],
        rx: mpsc::Receiver<std::io::Result<Bytes>>,
    ) -> Response<HttpBody> {
        response_with_body(status, headers, ChannelBody { rx }.boxed())
    }

    /// A response from a guest status and `name\tvalue\n` header block.
    fn response_with_body(status: u16, headers: &[u8], body: HttpBody) -> Response<HttpBody> {
        let mut builder =
            Response::builder().status(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR));
        for line in headers.split(|&b| b == b'\n') {
            if let Some(tab) = line.iter().position(|&b| b == b'\t')
                && let (Ok(name), Ok(val)) =
                    (HeaderName::from_bytes(&line[..tab]), HeaderValue::from_bytes(&line[tab + 1..]))
            {
                builder = builder.header(name, val);
            }
        }
        builder
            .body(body)
            .unwrap_or_else(|_| plain_response(StatusCode::INTERNAL_SERVER_ERROR, "failed building HTTP response"))
    }

    pub(crate) fn plain_response(status: StatusCode, msg: impl Into<Bytes>) -> Response<HttpBody> {
        Response::builder()
            .status(status)
            .header("content-type", "text/plain; charset=utf-8")
            .body(full_body(msg.into()))
            .unwrap()
    }

    /// Collect a request body up to [`MAX_HTTP_BODY_BYTES`]. A body that
    /// arrives in one frame is kept as is (no copy).
    async fn read_body(mut incoming: Incoming) -> std::result::Result<Bytes, Response<HttpBody>> {
        if hyper::body::Body::is_end_stream(&incoming) {
            return Ok(Bytes::new());
        }
        let mut first: Option<Bytes> = None;
        let mut joined: Vec<u8> = Vec::new();
        while let Some(frame) = incoming.frame().await {
            let frame = frame.map_err(|e| {
                plain_response(StatusCode::BAD_REQUEST, format!("error reading request body: {e}"))
            })?;
            let Ok(data) = frame.into_data() else { continue };
            let have = first.as_ref().map_or(0, Bytes::len) + joined.len();
            if have + data.len() > MAX_HTTP_BODY_BYTES {
                return Err(plain_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "request body exceeds microVM Slot 2 ingress limit",
                ));
            }
            if have == 0 {
                first = Some(data);
            } else {
                if let Some(f) = first.take() {
                    joined.reserve(f.len() + data.len());
                    joined.extend_from_slice(&f);
                }
                joined.extend_from_slice(&data);
            }
        }
        Ok(first.unwrap_or_else(|| Bytes::from(joined)))
    }

    async fn handle_http_request(
        worker: Rc<Worker>,
        req: Request<Incoming>,
    ) -> std::result::Result<Response<HttpBody>, Infallible> {
        if req.uri().path() == "/__offscript/metrics" {
            let snap = worker.counters.snapshot(0, worker.stateless_reset);
            let t2 = crate::tier2::global_telemetry();
            let payload = serde_json::json!({
                "requests": snap.requests,
                "errors": snap.errors,
                "total_kvm_run_us": snap.total_kvm_run_us,
                "total_exits": snap.total_exits,
                "resets": snap.resets,
                "batches": snap.batches,
                "batched_requests": snap.batched_requests,
                "gc_minors": snap.gc_minors,
                "gc_fulls": snap.gc_fulls,
                "tier2": {
                    "instrumented_units": t2.instrumented_units.load(std::sync::atomic::Ordering::Relaxed),
                    "instrumented_candidates": t2.instrumented_candidates.load(std::sync::atomic::Ordering::Relaxed),
                    "submissions": t2.feedback_submissions.load(std::sync::atomic::Ordering::Relaxed),
                    "background_compiles": t2.background_compiles.load(std::sync::atomic::Ordering::Relaxed),
                    "coalesced_batches": t2.coalesced_batches.load(std::sync::atomic::Ordering::Relaxed),
                    "super_modules": t2.super_modules.load(std::sync::atomic::Ordering::Relaxed),
                    "specialized_installs": t2.specialized_installs.load(std::sync::atomic::Ordering::Relaxed),
                    "cache_hits": t2.cache_hits.load(std::sync::atomic::Ordering::Relaxed),
                    "prop_sites": t2.specialized_prop_sites.load(std::sync::atomic::Ordering::Relaxed),
                    "hoisted_reads": t2.hoisted_receiver_reads.load(std::sync::atomic::Ordering::Relaxed),
                    "negative_folds": t2.folded_negative_reads.load(std::sync::atomic::Ordering::Relaxed),
                    "call_sites": t2.specialized_call_sites.load(std::sync::atomic::Ordering::Relaxed),
                }
            });
            let mut resp = Response::new(full_body(Bytes::from(payload.to_string())));
            *resp.status_mut() = StatusCode::OK;
            resp.headers_mut().insert(
                hyper::header::CONTENT_TYPE,
                hyper::header::HeaderValue::from_static("application/json"),
            );
            return Ok(resp);
        }
        let (parts, incoming) = req.into_parts();
        // The body is read before taking the VM, so a slow upload never
        // holds it up.
        let body = match read_body(incoming).await {
            Ok(body) => body,
            Err(resp) => return Ok(resp),
        };
        // A lone connection has nothing to batch with: skip the queue.
        if worker.batching && worker.connections.get() > 1 {
            let (reply, rx) = oneshot::channel();
            worker.queue.borrow_mut().push_back(Queued { parts, body, reply });
            worker.queued.notify_one();
            return Ok(rx.await.unwrap_or_else(|_| {
                plain_response(StatusCode::SERVICE_UNAVAILABLE, "microVM worker stopped")
            }));
        }
        let lease = worker.lease().await;
        Ok(serve_leased(&worker, lease, &parts, body).await)
    }

    /// `Host` of a request, for the ingress URL.
    fn request_host(parts: &hyper::http::request::Parts) -> &str {
        parts
            .headers
            .get(hyper::header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("127.0.0.1")
    }

    #[inline]
    fn http_method_code(m: &str) -> u8 {
        match m {
            "GET" => HTTP_METHOD_GET,
            "POST" => HTTP_METHOD_POST,
            "PUT" => HTTP_METHOD_PUT,
            "DELETE" => HTTP_METHOD_DELETE,
            "HEAD" => HTTP_METHOD_HEAD,
            "OPTIONS" => HTTP_METHOD_OPTIONS,
            "PATCH" => HTTP_METHOD_PATCH,
            _ => HTTP_METHOD_CUSTOM,
        }
    }

    /// Append one `\0FSQ` binary request record directly into `dst[pos..limit]`.
    /// Returns `Ok(new_pos)` or `Err(high_water)` if the record exceeds `limit`.
    fn encode_bin_record(
        dst: &mut [u8],
        pos: usize,
        limit: usize,
        method: &str,
        host: &str,
        path_and_query: &str,
        headers: &hyper::HeaderMap,
        body: &[u8],
    ) -> std::result::Result<usize, usize> {
        let limit = limit.min(dst.len());
        if pos + 12 > limit {
            return Err(pos);
        }
        let rec_start = pos;
        let text_start = pos + 12;
        let mut cur = text_start;

        macro_rules! push_bytes {
            ($slice:expr) => {{
                let s: &[u8] = $slice;
                let end = cur.saturating_add(s.len());
                if end > limit {
                    return Err(cur);
                }
                dst[cur..end].copy_from_slice(s);
                cur = end;
            }};
        }

        let mc = http_method_code(method);
        let binary_body = !body.is_ascii();
        let lazy = !binary_body && is_verbatim_method(method) && is_canonical_http_url(host, path_and_query);
        let has_text_body = !binary_body && !body.is_empty();

        if mc == HTTP_METHOD_CUSTOM {
            push_bytes!(&[1u8]);
            push_bytes!(method.as_bytes());
            push_bytes!(b"\t");
        }
        let url_start = cur;
        push_bytes!(b"http://");
        push_bytes!(host.as_bytes());
        push_bytes!(path_and_query.as_bytes());
        let url_end = cur;

        let url_ascii = dst[url_start..url_end].is_ascii();
        let url_len: u16 = if mc != HTTP_METHOD_CUSTOM
            && url_ascii
            && (url_end - url_start) < usize::from(u16::MAX)
        {
            (url_end - url_start) as u16
        } else {
            0
        };

        let mut wrote_headers = false;
        for (k, v) in headers.iter() {
            if let Ok(val) = v.to_str() {
                if !wrote_headers {
                    push_bytes!(b"\n");
                    wrote_headers = true;
                }
                push_bytes!(k.as_str().as_bytes());
                push_bytes!(b"\t");
                push_bytes!(val.as_bytes());
                push_bytes!(b"\n");
            }
        }
        if has_text_body {
            if wrote_headers {
                push_bytes!(b"\n");
            } else {
                push_bytes!(b"\n\n");
            }
            push_bytes!(body);
        }
        let text_len = (cur - text_start) as u32;
        let bin_body_len = if binary_body {
            push_bytes!(body);
            body.len() as u32
        } else {
            0u32
        };

        let mut req_flags: u8 = 0;
        if lazy {
            req_flags |= HTTP_REQ_FLAG_LAZY;
        }
        if binary_body {
            req_flags |= HTTP_REQ_FLAG_BINARY_BODY;
        }
        if wrote_headers {
            req_flags |= HTTP_REQ_FLAG_HAS_HEADERS;
        }
        if has_text_body {
            req_flags |= HTTP_REQ_FLAG_HAS_TEXT_BODY;
        }
        // `HeaderName::as_str()` and `HeaderValue::to_str()` guarantee ASCII;
        // `!binary_body` already verified `body.is_ascii()`.
        if url_ascii && !binary_body && (mc != HTTP_METHOD_CUSTOM || method.is_ascii()) {
            req_flags |= HTTP_REQ_FLAG_TEXT_ASCII;
        }

        dst[rec_start] = req_flags;
        dst[rec_start + 1] = mc;
        dst[rec_start + 2..rec_start + 4].copy_from_slice(&url_len.to_le_bytes());
        dst[rec_start + 4..rec_start + 8].copy_from_slice(&text_len.to_le_bytes());
        dst[rec_start + 8..rec_start + 12].copy_from_slice(&bin_body_len.to_le_bytes());
        Ok(cur)
    }

    fn encode_bin_single(
        dst: &mut [u8],
        method: &str,
        host: &str,
        path_and_query: &str,
        headers: &hyper::HeaderMap,
        body: &[u8],
    ) -> std::result::Result<usize, usize> {
        if dst.len() < 8 {
            return Err(0);
        }
        dst[0..4].copy_from_slice(&HTTP_INGRESS_BIN_MAGIC);
        dst[4..6].copy_from_slice(&1u16.to_le_bytes());
        dst[6..8].copy_from_slice(&0u16.to_le_bytes());
        encode_bin_record(dst, 8, dst.len(), method, host, path_and_query, headers, body)
    }

    /// Encode a prefix (`2..=batch.len()`) directly into Slot 2 as a `\0FSQ`
    /// binary batch (up to [`BIN_BATCH_MAX_INGRESS`]). Sets `encoded_out` to
    /// the number of encoded requests; returns `Err(high_water)` when fewer
    /// than 2 requests fit.
    fn encode_bin_batch(
        dst: &mut [u8],
        batch: &[Queued],
        encoded_out: &mut usize,
    ) -> std::result::Result<usize, usize> {
        let limit = BIN_BATCH_MAX_INGRESS.min(dst.len());
        if limit < 8 {
            *encoded_out = 0;
            return Err(0);
        }
        dst[0..4].copy_from_slice(&HTTP_INGRESS_BIN_MAGIC);
        dst[6..8].copy_from_slice(&0u16.to_le_bytes());
        let mut pos = 8usize;
        let mut high_water = 8usize;
        let mut count = 0usize;
        for q in batch {
            let path_and_query = q.parts.uri.path_and_query().map_or("/", |pq| pq.as_str());
            match encode_bin_record(
                dst,
                pos,
                limit,
                q.parts.method.as_str(),
                request_host(&q.parts),
                path_and_query,
                &q.parts.headers,
                &q.body,
            ) {
                Ok(next) => {
                    pos = next;
                    high_water = high_water.max(next);
                    count += 1;
                }
                Err(hw) => {
                    high_water = high_water.max(hw);
                    break;
                }
            }
        }
        *encoded_out = count;
        if count < 2 {
            return Err(high_water);
        }
        dst[4..6].copy_from_slice(&(count as u16).to_le_bytes());
        Ok(pos)
    }

    ///Largest `FSQ2` direct `Variant::Http` packet batch written straight into Slot 2.
    const FSQ2_BATCH_MAX_INGRESS: usize = 256 << 10;

    /// Append one pre-framed `Variant::Http` compact `kind = 1` request packet
    /// (`[pkt_len: u32 LE][20-byte header][compact metadata][body]`) directly
    /// into `dst[pos..limit]` with zero intermediate heap allocations.
    #[allow(clippy::too_many_arguments)]
    fn encode_fsq2_packet(
        dst: &mut [u8],
        pos: usize,
        limit: usize,
        req_id: u32,
        method: &str,
        host: &str,
        uri: &hyper::Uri,
        headers: &hyper::HeaderMap,
        body: &[u8],
    ) -> std::result::Result<usize, usize> {
        const COMPACT: u32 = 1 << 31;
        const HEADER_SIZE: usize = 20;
        const MAX_METADATA: usize = 64 * 1024;
        const FRAME_CAP: usize = crate::http::guest::FRAME_CAPACITY;

        let limit = limit.min(dst.len());
        let Some(pkt_start) = pos.checked_add(4) else {
            return Err(pos);
        };
        let Some(meta_start) = pkt_start.checked_add(HEADER_SIZE) else {
            return Err(pos);
        };
        let Some(mut cur) = meta_start.checked_add(4) else {
            return Err(pos);
        };
        if cur > limit || headers.len() > 256 {
            return Err(pos);
        }

        macro_rules! push_bytes {
            ($slice:expr) => {{
                let s: &[u8] = $slice;
                let end = cur.saturating_add(s.len());
                if end > limit {
                    return Err(cur);
                }
                dst[cur..end].copy_from_slice(s);
                cur = end;
            }};
        }

        // 1. URL: `http://{host}{path_and_query}` (or verbatim scheme/authority for absolute-form targets)
        let url_len_at = cur;
        push_bytes!(&[0; 4]);
        let url_body_start = cur;
        if let (Some(scheme), Some(authority)) = (uri.scheme_str(), uri.authority()) {
            push_bytes!(scheme.as_bytes());
            push_bytes!(b"://");
            push_bytes!(authority.as_str().as_bytes());
        } else {
            push_bytes!(b"http://");
            push_bytes!(host.as_bytes());
        }
        let pq = uri
            .path_and_query()
            .map(|pq| pq.as_str())
            .filter(|s| s.starts_with('/'))
            .unwrap_or("/");
        push_bytes!(pq.as_bytes());
        let url_len = cur - url_body_start;
        dst[url_len_at..url_len_at + 4].copy_from_slice(&(url_len as u32).to_le_bytes());

        // 2. Method
        let m_bytes = method.as_bytes();
        push_bytes!(&(m_bytes.len() as u32).to_le_bytes());
        push_bytes!(m_bytes);

        // 3. Headers (`count` + pairs of `[klen][k][vlen][latin1_utf8(v)]`)
        push_bytes!(&(headers.len() as u32).to_le_bytes());
        for (name, value) in headers.iter() {
            let k = name.as_str().as_bytes();
            push_bytes!(&(k.len() as u32).to_le_bytes());
            push_bytes!(k);
            let v = value.as_bytes();
            if v.is_ascii() {
                push_bytes!(&(v.len() as u32).to_le_bytes());
                push_bytes!(v);
            } else {
                let vlen_at = cur;
                push_bytes!(&[0; 4]);
                let v_start = cur;
                for &b in v {
                    if b < 0x80 {
                        push_bytes!(&[b]);
                    } else {
                        push_bytes!(&[0xc0 | (b >> 6), 0x80 | (b & 0x3f)]);
                    }
                }
                let v_written = cur - v_start;
                dst[vlen_at..vlen_at + 4].copy_from_slice(&(v_written as u32).to_le_bytes());
            }
        }

        let ml = cur - meta_start;
        if ml > MAX_METADATA || HEADER_SIZE + ml + body.len() > FRAME_CAP {
            return Err(cur);
        }
        push_bytes!(body);

        dst[meta_start..meta_start + 4].copy_from_slice(&7u32.to_le_bytes());
        for (i, n) in [1 | COMPACT, req_id, 1u32, ml as u32, body.len() as u32]
            .into_iter()
            .enumerate()
        {
            dst[pkt_start + i * 4..pkt_start + i * 4 + 4].copy_from_slice(&n.to_le_bytes());
        }
        let pkt_len = (cur - pkt_start) as u32;
        dst[pos..pos + 4].copy_from_slice(&pkt_len.to_le_bytes());
        Ok(cur)
    }

    fn encode_fsq2_single(
        dst: &mut [u8],
        method: &str,
        host: &str,
        uri: &hyper::Uri,
        headers: &hyper::HeaderMap,
        body: &[u8],
    ) -> std::result::Result<usize, usize> {
        if dst.len() < 8 {
            return Err(0);
        }
        dst[0..4].copy_from_slice(&HTTP_INGRESS_PACKET_BATCH_MAGIC);
        dst[4..6].copy_from_slice(&1u16.to_le_bytes());
        dst[6..8].copy_from_slice(&0u16.to_le_bytes());
        encode_fsq2_packet(dst, 8, dst.len(), 2, method, host, uri, headers, body)
    }

    fn encode_fsq2_batch(
        dst: &mut [u8],
        batch: &[Queued],
        encoded_out: &mut usize,
    ) -> std::result::Result<usize, usize> {
        let limit = FSQ2_BATCH_MAX_INGRESS.min(dst.len());
        if limit < 8 {
            *encoded_out = 0;
            return Err(0);
        }
        dst[0..4].copy_from_slice(&HTTP_INGRESS_PACKET_BATCH_MAGIC);
        dst[6..8].copy_from_slice(&0u16.to_le_bytes());
        let mut pos = 8usize;
        let mut high_water = 8usize;
        let mut count = 0usize;
        for (idx, q) in batch.iter().enumerate() {
            // Even request IDs (`2, 4, ...`) match `src/http/server.rs` (odd IDs
            // are reserved for guest-initiated outbound `fetch()` in `web.js`).
            let req_id = ((idx + 1) * 2) as u32;
            match encode_fsq2_packet(
                dst,
                pos,
                limit,
                req_id,
                q.parts.method.as_str(),
                request_host(&q.parts),
                &q.parts.uri,
                &q.parts.headers,
                &q.body,
            ) {
                Ok(next) => {
                    pos = next;
                    high_water = high_water.max(next);
                    count += 1;
                }
                Err(hw) => {
                    high_water = high_water.max(hw);
                    break;
                }
            }
        }
        *encoded_out = count;
        if count < 2 {
            return Err(high_water);
        }
        dst[4..6].copy_from_slice(&(count as u16).to_le_bytes());
        Ok(pos)
    }

    #[inline]
    fn fast_header_name(bytes: &[u8]) -> Option<HeaderName> {
        match bytes {
            b"content-type" => Some(hyper::header::CONTENT_TYPE),
            b"content-length" => Some(hyper::header::CONTENT_LENGTH),
            b"cache-control" => Some(hyper::header::CACHE_CONTROL),
            b"set-cookie" => Some(hyper::header::SET_COOKIE),
            b"location" => Some(hyper::header::LOCATION),
            b"vary" => Some(hyper::header::VARY),
            b"etag" => Some(hyper::header::ETAG),
            _ => HeaderName::from_bytes(bytes).ok(),
        }
    }

    #[inline]
    fn fast_header_value(bytes: &[u8]) -> Option<HeaderValue> {
        match bytes {
            b"application/json" => Some(HeaderValue::from_static("application/json")),
            b"text/plain;charset=UTF-8" => Some(HeaderValue::from_static("text/plain;charset=UTF-8")),
            b"text/plain; charset=UTF-8" => Some(HeaderValue::from_static("text/plain; charset=UTF-8")),
            b"text/html; charset=UTF-8" => Some(HeaderValue::from_static("text/html; charset=UTF-8")),
            b"application/json; charset=UTF-8" => {
                Some(HeaderValue::from_static("application/json; charset=UTF-8"))
            }
            _ => HeaderValue::from_bytes(bytes).ok(),
        }
    }

    /// Decode one `FSB1` binary response frame directly out of Slot 4 into a
    /// `hyper::Response` with zero intermediate `Vec` or string copies.
    fn decode_fsb1_frame(buf: &[u8], pos: &mut usize) -> Option<Response<HttpBody>> {
        let p = *pos;
        if p + 8 > buf.len() {
            return None;
        }
        let status = u16::from_le_bytes([buf[p], buf[p + 1]]);
        let header_count = u16::from_le_bytes([buf[p + 2], buf[p + 3]]) as usize;
        let body_len = u32::from_le_bytes([buf[p + 4], buf[p + 5], buf[p + 6], buf[p + 7]]) as usize;
        let mut cur = p + 8;
        let mut headers = hyper::HeaderMap::with_capacity(header_count);
        for _ in 0..header_count {
            if cur + 4 > buf.len() {
                return None;
            }
            let klen = u16::from_le_bytes([buf[cur], buf[cur + 1]]) as usize;
            let vlen = u16::from_le_bytes([buf[cur + 2], buf[cur + 3]]) as usize;
            cur += 4;
            let v_end = cur.checked_add(klen)?.checked_add(vlen)?;
            if v_end > buf.len() {
                return None;
            }
            let k = &buf[cur..cur + klen];
            let v = &buf[cur + klen..v_end];
            cur = v_end;
            if let (Some(name), Some(val)) = (fast_header_name(k), fast_header_value(v)) {
                headers.append(name, val);
            }
        }
        let body_end = cur.checked_add(body_len)?;
        if body_end > buf.len() {
            return None;
        }
        let body = Bytes::copy_from_slice(&buf[cur..body_end]);
        *pos = body_end;
        let mut resp = Response::new(full_body(body));
        *resp.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        *resp.headers_mut() = headers;
        Some(resp)
    }

    /// SWAR 8-byte accelerated UTF-8 byte length corresponding to `units` UTF-16
    /// code units at the start of `bytes`.
    #[inline]
    fn utf8_len_of_utf16_units_fast(bytes: &[u8], units: usize) -> Option<usize> {
        if let Some(head) = bytes.get(..units)
            && head.is_ascii()
        {
            return Some(units);
        }
        let mut i = 0usize;
        let mut u = 0usize;
        while u < units {
            let rem_u = units - u;
            let rem_b = bytes.len().saturating_sub(i);
            let avail = rem_u.min(rem_b);
            if avail >= 8 {
                let w = u64::from_ne_bytes(bytes[i..i + 8].try_into().unwrap());
                if (w & 0x8080_8080_8080_8080) == 0 {
                    i += 8;
                    u += 8;
                    continue;
                }
            }
            let (width, n) = match *bytes.get(i)? {
                0x00..=0x7f => (1, 1),
                0xf0..=0xff => (4, 2),
                0xe0..=0xef => (3, 1),
                _ => (2, 1),
            };
            i += width;
            u += n;
        }
        (u == units && i <= bytes.len()).then_some(i)
    }

    /// Decode one `STATUS\n(k\tv\n)*\nbody` frame straight from Slot 4 into a
    /// `hyper::Response` using static header fast paths and one body copy.
    #[inline]
    fn decode_fsb2_frame(raw: &[u8]) -> Option<Response<HttpBody>> {
        let (status, rest) = if let Some(after) = raw.strip_prefix(b"200\n") {
            (StatusCode::OK, after)
        } else {
            let nl = raw.iter().position(|&b| b == b'\n')?;
            let code: u16 = std::str::from_utf8(&raw[..nl]).ok()?.parse().ok()?;
            (StatusCode::from_u16(code).ok()?, &raw[nl + 1..])
        };
        let mut headers = hyper::HeaderMap::with_capacity(4);
        let mut pos = 0usize;
        let mut body_start = rest.len();
        while pos < rest.len() {
            let eol = rest[pos..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(rest.len(), |e| pos + e);
            if eol == pos {
                body_start = (pos + 1).min(rest.len());
                break;
            }
            let line = &rest[pos..eol];
            if let Some(tab) = line.iter().position(|&b| b == b'\t')
                && let (Some(name), Some(val)) =
                    (fast_header_name(&line[..tab]), fast_header_value(&line[tab + 1..]))
            {
                headers.append(name, val);
            }
            pos = eol + 1;
        }
        let body = Bytes::copy_from_slice(&rest[body_start..]);
        let mut resp = Response::new(full_body(body));
        *resp.status_mut() = status;
        *resp.headers_mut() = headers;
        Some(resp)
    }

    fn decode_fsb1_single(buf: &[u8]) -> Option<Response<HttpBody>> {
        if let Some(rest) = buf.strip_prefix(b"FSB2;1;\n") {
            return decode_fsb2_frame(rest);
        }
        if buf.len() < 8 || buf[..4] != HTTP_EGRESS_BIN_MAGIC {
            return None;
        }
        let count = u16::from_le_bytes([buf[4], buf[5]]) as usize;
        if count != 1 {
            return None;
        }
        let mut pos = 8usize;
        decode_fsb1_frame(buf, &mut pos)
    }

    fn decode_fsb1_batch(buf: &[u8], out: &mut Vec<Response<HttpBody>>) -> Option<(usize, bool)> {
        if let Some(rest) = buf.strip_prefix(b"FSB2;") {
            let nl = rest.iter().position(|&b| b == b'\n')?;
            let hdr = &rest[..nl];
            let body = &rest[nl + 1..];
            let semi = hdr.iter().position(|&b| b == b';')?;
            let (count_b, lens) = (&hdr[..semi], &hdr[semi + 1..]);
            let (count_b, in_flight) = match count_b.strip_suffix(b"+") {
                Some(c) => (c, true),
                None => (count_b, false),
            };
            let done: usize = std::str::from_utf8(count_b).ok()?.parse().ok()?;
            out.reserve(done);
            let mut pos = 0usize;
            for len in lens.split(|&b| b == b',').filter(|l| !l.is_empty()) {
                let units: usize = std::str::from_utf8(len).ok()?.parse().ok()?;
                let n = utf8_len_of_utf16_units_fast(&body[pos..], units)?;
                out.push(decode_fsb2_frame(&body[pos..pos + n])?);
                pos += n;
                if body.get(pos) != Some(&b'\n') {
                    return None;
                }
                pos += 1;
            }
            return (out.len() == done).then_some((done, in_flight));
        }
        if buf.len() < 8 || buf[..4] != HTTP_EGRESS_BIN_MAGIC {
            return None;
        }
        let count = u16::from_le_bytes([buf[4], buf[5]]) as usize;
        let in_flight = (buf[6] & HTTP_EGRESS_FLAG_IN_FLIGHT) != 0;
        let mut pos = 8usize;
        out.reserve(count);
        for _ in 0..count {
            out.push(decode_fsb1_frame(buf, &mut pos)?);
        }
        Some((count, in_flight))
    }

    /// Run one request's own turn on the leased VM.
    async fn serve_leased(
        worker: &Rc<Worker>,
        lease: VmLease,
        parts: &hyper::http::request::Parts,
        body: Bytes,
    ) -> Response<HttpBody> {
        let path_and_query = parts.uri.path_and_query().map_or("/", |pq| pq.as_str());
        let posted = match worker.handler_kind {
            HandlerKind::Http => {
                let variant_http = worker.variant_http;
                match worker.vm.borrow_mut().begin_http_write(|dst| {
                    if variant_http {
                        encode_fsq2_single(
                            dst,
                            parts.method.as_str(),
                            request_host(parts),
                            &parts.uri,
                            &parts.headers,
                            &body,
                        )
                    } else {
                        encode_bin_single(
                            dst,
                            parts.method.as_str(),
                            request_host(parts),
                            path_and_query,
                            &parts.headers,
                            &body,
                        )
                    }
                }) {
                    Ok(true) => Some(Ok(())),
                    Ok(false) => None,
                    Err(e) => Some(Err(e)),
                }
            }
            HandlerKind::Raw | HandlerKind::Script => {
                let ingress: &[u8] = if body.is_empty() { path_and_query.as_bytes() } else { &body };
                (ingress.len() <= SLOT2_INGRESS_MAX_LEN as usize).then(|| worker.vm.borrow_mut().begin_http(ingress))
            }
        };
        drop(body);
        match posted {
            None => plain_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "encoded request exceeds microVM Slot 2 ingress capacity",
            ),
            Some(Err(e)) => {
                // Count it and rewind the VM to its template.
                worker.finish(TurnStats::default(), true);
                drop(lease);
                plain_response(StatusCode::INTERNAL_SERVER_ERROR, format!("microVM error: {e:#}"))
            }
            Some(Ok(())) => run_turn(worker, lease).await,
        }
    }

    /// A batching worker's request loop (`docs/vm-serve-request-batching.md`).
    /// Once the VM is free it runs what is queued: one request through its
    /// own turn, two or more in one batch turn. After a turn that batched it
    /// first yields once, so every connection of this thread with a request
    /// ready (including ones the I/O driver finds in that zero-timeout poll)
    /// queues it. Turns of one request each skip that extra scheduler pass;
    /// a burst still batches, as the connections one I/O poll wakes all
    /// queue before the runner runs.
    async fn batch_runner(worker: Rc<Worker>) {
        let mut batch: Vec<Queued> = Vec::with_capacity(BATCH_MAX_REQUESTS);
        loop {
            if worker.queue.borrow().is_empty() {
                worker.queued.notified().await;
                continue;
            }
            let lease = worker.lease().await;
            if worker.batch_hot.get() {
                tokio::task::yield_now().await;
            }
            worker.take_queued(&mut batch);
            worker.batch_hot.set(batch.len() > 1);
            match batch.len() {
                0 => drop(lease),
                1 => {
                    let q = batch.pop().expect("one request");
                    let response = serve_leased(&worker, lease, &q.parts, q.body).await;
                    let _ = q.reply.send(response);
                }
                _ => run_batch(&worker, lease, &mut batch).await,
            }
            batch.clear();
        }
    }

    /// Encode a prefix of `batch` as one `M` ingress in `scratch`: `M` +
    /// (7-digit length + `L`/`E` request)*. Stops before a request with a
    /// byte body (`B` framing) or one that would grow the ingress past
    /// [`BATCH_MAX_INGRESS`]. Returns how many requests it holds.
    #[cfg(test)]
    fn encode_batch(scratch: &mut Vec<u8>, batch: &[Queued]) -> usize {
        scratch.clear();
        scratch.push(b'M');
        for (i, q) in batch.iter().enumerate() {
            let start = scratch.len();
            scratch.extend_from_slice(b"0000000");
            let path_and_query = q.parts.uri.path_and_query().map_or("/", |pq| pq.as_str());
            encode_http_ingress_into(
                scratch,
                q.parts.method.as_str(),
                request_host(&q.parts),
                path_and_query,
                &q.parts.headers,
                &q.body,
            );
            if scratch[start + 7] == offscript_unikernel_abi::HTTP_INGRESS_PREFIX_BINARY
                || scratch.len() > BATCH_MAX_INGRESS
            {
                scratch.truncate(start);
                return i;
            }
            let mut len = scratch.len() - start - 7;
            for digit in scratch[start..start + 7].iter_mut().rev() {
                *digit = b'0' + (len % 10) as u8;
                len /= 10;
            }
        }
        batch.len()
    }

    /// The epilogue's classic batch reply: header line and the concatenated egress.
    #[cfg(test)]
    pub(super) struct BatchReply {
        pub(super) header: Bytes,
        pub(super) body: Bytes,
    }

    /// `x-offscript-batch\tN[+];LEN,..` -> (settled replies, one in flight, lengths).
    #[cfg(test)]
    pub(super) fn parse_batch_header(header: &[u8]) -> Option<(usize, bool, &[u8])> {
        let line = header.strip_prefix(BATCH_REPLY_HEADER)?;
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let semi = line.iter().position(|&b| b == b';')?;
        let (count, lens) = (&line[..semi], &line[semi + 1..]);
        let (count, in_flight) = match count.strip_suffix(b"+") {
            Some(c) => (c, true),
            None => (count, false),
        };
        let done = std::str::from_utf8(count).ok()?.parse().ok()?;
        Some((done, in_flight, lens))
    }

    /// Bytes of the UTF-8 text at the start of `bytes` that holds `units`
    /// UTF-16 code units (the guest's `String.length`), or `None` when
    /// `bytes` ends first. The guest writes 1-3 byte sequences for one unit
    /// (a lone surrogate as U+FFFD) and 4-byte ones for a surrogate pair.
    #[cfg(test)]
    fn utf8_len_of_utf16_units(bytes: &[u8], units: usize) -> Option<usize> {
        if let Some(head) = bytes.get(..units)
            && head.is_ascii()
        {
            return Some(units);
        }
        let (mut i, mut u) = (0usize, 0usize);
        while u < units {
            let (width, n) = match *bytes.get(i)? {
                0x00..=0x7f => (1, 1),
                0xf0..=0xff => (4, 2),
                0xe0..=0xef => (3, 1),
                _ => (2, 1),
            };
            i += width;
            u += n;
        }
        (u == units && i <= bytes.len()).then_some(i)
    }

    /// Split a batch reply into its settled responses, in request order.
    #[cfg(test)]
    pub(super) fn split_batch_reply(reply: &BatchReply, lens: &[u8], done: usize, out: &mut Vec<Bytes>) -> Option<()> {
        let mut pos = 0usize;
        for len in lens.split(|&b| b == b',').filter(|l| !l.is_empty()) {
            let units: usize = std::str::from_utf8(len).ok()?.parse().ok()?;
            let n = utf8_len_of_utf16_units(&reply.body[pos..], units)?;
            out.push(reply.body.slice(pos..pos + n));
            pos += n;
            if reply.body.get(pos) != Some(&b'\n') {
                return None;
            }
            pos += 1;
        }
        (out.len() == done).then_some(())
    }

    /// Run a posted `\0FSQ` binary batch turn to completion, decoding `FSB1`
    /// frames directly from Slot 4 with zero `HC_HTTP_STREAM_CHUNK` exits and
    /// zero intermediate buffer copies.
    async fn batch_turn_binary(
        worker: &Rc<Worker>,
        stats: &mut TurnStats,
        fetched: &mut bool,
        replies: &mut Vec<Response<HttpBody>>,
    ) -> Result<(usize, bool)> {
        let mut turn = HttpTurn::default();
        let mut resume = Resume::Begin;
        loop {
            match worker.step_with(&mut turn, &mut |_| true, resume, stats)? {
                HttpStep::Done => break,
                HttpStep::Fetch(req) => {
                    *fetched = true;
                    let id = req.fetch_id;
                    resume = Resume::Fetch(id, worker.fetch(req).await);
                }
                HttpStep::Backpressure => resume = Resume::Stream,
                HttpStep::Storage(_) => bail!(NO_STORAGE),
            }
        }
        ensure!(turn.slot4_binary(), "binary batch turn did not return FSB1 in Slot 4");
        let vm = worker.vm.borrow();
        let buf = vm.slot4_slice(turn.slot4_len());
        decode_fsb1_batch(buf, replies).context("malformed FSB1 binary batch reply")
    }

    /// Run two or more queued requests in one zero-rope binary batch turn
    /// (`\0FSQ` in Slot 2 -> `FSB1` in Slot 4). Replies that settle within it
    /// go out together; the first request that does not (pending promise, byte
    /// or streamed body, or Slot 4 overflow) finishes in a follow-up `C` turn
    /// exactly as its own turn would, and the requests after it go back to the
    /// head of the queue. A failed turn rewinds the VM and reruns every request
    /// of the batch on its own.
    async fn run_batch(worker: &Rc<Worker>, lease: VmLease, batch: &mut Vec<Queued>) {
        let mut stats = TurnStats::default();
        let mut fetched = false;
        let mut encoded = 0usize;
        let variant_http = worker.variant_http;
        let posted = worker.vm.borrow_mut().begin_http_write(|dst| {
            if variant_http {
                encode_fsq2_batch(dst, batch, &mut encoded)
            } else {
                encode_bin_batch(dst, batch, &mut encoded)
            }
        });
        match posted {
            Ok(true) => {}
            Ok(false) => {
                // Fewer than 2 requests fit in the batch window: run the first alone.
                worker.requeue_front(batch.drain(1..));
                let q = batch.pop().expect("one request");
                let response = serve_leased(worker, lease, &q.parts, q.body).await;
                let _ = q.reply.send(response);
                return;
            }
            Err(_) => {
                worker.finish_batch(stats, 0, false, true);
                worker.batch_backoff.set(worker.batch_backoff.get().max(batch.len() as u32));
                worker.requeue_front(batch.drain(..));
                drop(lease);
                return;
            }
        }
        worker.requeue_front(batch.drain(encoded..));

        let mut replies = Vec::with_capacity(batch.len());
        let parsed = match batch_turn_binary(worker, &mut stats, &mut fetched, &mut replies).await {
            Ok((done, in_flight)) if done + usize::from(in_flight) <= batch.len() => {
                Some((done, in_flight))
            }
            _ => None,
        };
        if fetched {
            worker.batch_backoff.set(BATCH_FETCH_BACKOFF_TURNS);
        }
        let Some((done, in_flight)) = parsed else {
            // The VM failed mid-batch: rewind it and rerun each request on
            // its own, so each gets the reply its own turn gives.
            worker.finish_batch(stats, 0, false, true);
            worker.batch_backoff.set(worker.batch_backoff.get().max(batch.len() as u32));
            worker.requeue_front(batch.drain(..));
            drop(lease);
            return;
        };
        let (epoch_reset_due, fallback_gc) =
            worker.finish_batch(stats, done as u64, in_flight, false);
        let mut rest = batch.drain(..);
        for resp in replies {
            let q = rest.next().expect("a request per reply");
            let _ = q.reply.send(resp);
        }
        let resumed = if in_flight { rest.next() } else { None };
        worker.requeue_front(rest);
        let Some(q) = resumed else {
            if epoch_reset_due {
                // Let the settled replies flush to their sockets before running
                // surgical `RESET_DIRTY`; `lease` holds the VM until done.
                let w = worker.clone();
                tokio::task::spawn_local(async move {
                    tokio::task::yield_now().await;
                    w.perform_reset(true, fallback_gc);
                    drop(lease);
                });
            } else {
                drop(lease);
            }
            return;
        };
        // Let the settled replies go out before the turn that finishes the
        // in-flight request (which may wait on timers in the guest).
        tokio::task::yield_now().await;
        let response = match worker.vm.borrow_mut().begin_http(b"C") {
            Ok(()) => None,
            Err(e) => Some(e),
        };
        let response = match response {
            None => run_turn(worker, lease).await,
            Some(e) => {
                worker.finish(TurnStats::default(), true);
                drop(lease);
                plain_response(StatusCode::INTERNAL_SERVER_ERROR, format!("microVM error: {e:#}"))
            }
        };
        let _ = q.reply.send(response);
    }

    /// Counts a connection in [`Worker::connections`] while it is open.
    struct OpenConnection(Rc<Worker>);

    impl OpenConnection {
        fn new(worker: &Rc<Worker>) -> Self {
            worker.connections.set(worker.connections.get() + 1);
            Self(worker.clone())
        }
    }

    impl Drop for OpenConnection {
        fn drop(&mut self) {
            self.0.connections.set(self.0.connections.get() - 1);
        }
    }

    /// One worker's accept loop on its own `SO_REUSEPORT` listener; every
    /// connection is served by a local task on this thread.
    async fn accept_loop(worker: Rc<Worker>, listener: tokio::net::TcpListener, mut stop: watch::Receiver<bool>) {
        while !*stop.borrow_and_update() {
            let stream = tokio::select! {
                biased;
                _ = stop.changed() => break,
                res = listener.accept() => match res {
                    Ok((stream, _)) => stream,
                    Err(_) => {
                        // Out of descriptors or an aborted handshake: back off
                        // briefly instead of spinning.
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                        continue;
                    }
                },
            };
            let _ = stream.set_nodelay(true);
            let w = worker.clone();
            let open = OpenConnection::new(&worker);
            tokio::task::spawn_local(async move {
                let _open = open;
                let svc = service_fn(move |req| handle_http_request(w.clone(), req));
                let _ = hyper::server::conn::http1::Builder::new()
                    .keep_alive(true)
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
        drop(listener);
        // Let an in-flight turn (a stream or a `fetch()` wait) finish.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), worker.lease()).await;
    }

    pub struct VmHttpServer {
        pub address: SocketAddr,
        pub handler_kind: HandlerKind,
        /// `true` when `--whole-program` compiled the app directly with `Variant::Http`
        /// (`offscript.http.dispatch` + `FSQ2` -> `FSB1`), eliminating `VM_HTTP_EPILOGUE`.
        pub variant_http: bool,
        pub workers: usize,
        pub stateless_reset: bool,
        /// Always `false`: workers run their vCPU on their own I/O thread.
        pub spsc: bool,
        pub startup_ms: f64,
        pub l1_pages: usize,
        stop: watch::Sender<bool>,
        worker_threads: Vec<ThreadHandle<()>>,
        counters: Arc<VmCounters>,
    }

    /// What every worker restores from: the `[L0 + L1]` template and one
    /// read-only Slot 1 copy of `unit.cwasm` shared by all workers.
    struct ServeImage {
        kvm: kvm_ioctls::Kvm,
        kernel: Arc<UnikernelImage>,
        template: Arc<MaterializedSnapshot>,
        slot1: Arc<offscript_unikernel_vmm::HostMapping>,
        cwasm_len: usize,
        cwasm_sha256: [u8; 32],
        handler_kind: HandlerKind,
        variant_http: bool,
        l1_pages: usize,
        gc_heap_initial_bytes: u64,
    }

    impl ServeImage {
        fn slot1(&self) -> Slot1Target<'static> {
            Slot1Target::Shared {
                mapping: self.slot1.clone(),
                cwasm_len: self.cwasm_len,
                sha256: self.cwasm_sha256,
            }
        }
    }

    fn shared_slot1(cwasm: &[u8]) -> Result<(Arc<offscript_unikernel_vmm::HostMapping>, [u8; 32])> {
        let mut m = WarmVm::slot1_mapping(cwasm.len())?;
        m.as_mut_slice()[..cwasm.len()].copy_from_slice(cwasm);
        Ok((Arc::new(m), offscript_unikernel_vmm::snapshot::sha256_bytes(cwasm)))
    }

    fn dynamic_backend(
        gc_heap_initial_bytes: u64,
        module_base_dir: Option<PathBuf>,
    ) -> Box<crate::unikernel_dynamic::OffscriptDynamicBackend> {
        Box::new(crate::unikernel_dynamic::OffscriptDynamicBackend::new(
            crate::unikernel_dynamic::DynamicBackendConfig {
                gc_heap_initial_bytes,
                module_base_dir,
                ..Default::default()
            },
        ))
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct WholeProgramCacheMeta {
        format_version: u32,
        elf_sha256: String,
        slot0_sha256: String,
        cwasm_sha256: String,
        legacy_linear_memory: bool,
        handler_kind: HandlerKind,
        #[serde(default)]
        variant_http: bool,
        gc_heap_initial_bytes: u64,
        gc_heap_target_bytes: u64,
        gc_nursery_bytes: u32,
        l1_gc_opt_flags: u32,
        source_hashes: Vec<(String, String)>,
    }

    fn inspect_module_entry_kind(js: &str) -> Result<(bool, bool, bool, HandlerKind)> {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, js, SourceType::mjs()).parse();
        let semantic = oxc_semantic::SemanticBuilder::new().build(&parsed.program);
        crate::module_bundle::check_static_vm_source(&parsed.program, semantic.semantic.scoping())?;
        let unresolved = semantic.semantic.scoping().root_unresolved_references();
        let mut is_module = false;
        let mut exports_default = false;
        for stmt in &parsed.program.body {
            match stmt {
                Statement::ImportDeclaration(_) | Statement::ExportAllDeclaration(_) => {
                    is_module = true;
                }
                Statement::ExportNamedDeclaration(decl) => {
                    is_module = true;
                    exports_default |= decl
                        .specifiers
                        .iter()
                        .any(|s| s.exported.name() == "default");
                }
                Statement::ExportDefaultDeclaration(_) => exports_default = true,
                _ => {}
            }
        }
        let calls_serve =
            unresolved.contains_key("serve") || unresolved.contains_key("addEventListener");
        let assigns_module_host = js.contains("__es.module_host");
        let kind = if assigns_module_host && !exports_default && !calls_serve {
            HandlerKind::Raw
        } else {
            HandlerKind::Http
        };
        Ok((is_module, exports_default, calls_serve, kind))
    }

    /// Compile a single dedicated app + runtime as one whole-program `.cwasm`
    /// (`Inlining::Yes`, fixed GC heap, and fixed primary linear memory) into
    /// Slot 1, boot directly to `L1` (`HC_READY_FOR_REQUEST`), and cache both
    /// `.cwasm` and `L1` snapshot in `--cache-dir`.
    fn prepare_whole_program_image(
        kvm: kvm_ioctls::Kvm,
        input: &Path,
        mode_js: bool,
        legacy_linear_memory: bool,
        prewarm_opts: &PrewarmOptions,
        gc_cfg: GcRuntimeConfig,
    ) -> Result<ServeImage> {
        ensure!(
            !is_uksnap_path(input),
            "--whole-program compiles source input (.js/.mjs/.ts), not a split .uksnap bundle"
        );
        let base_dir = resolve_cache_dir(prewarm_opts.cache_dir.as_deref())?;
        let elf_path = find_unikernel_elf(prewarm_opts.unikernel_elf.as_deref(), Some(&base_dir))?;
        let elf_bytes = fs::read(&elf_path)
            .with_context(|| format!("reading unikernel ELF {}", elf_path.display()))?;
        let elf_sha = hex_encode(&sha256_bytes(&elf_bytes));
        let tz_data = pack_default_tzif_blob().unwrap_or_default();
        let intl_data = default_intl_data_blob_ref();
        let kernel = Arc::new(
            UnikernelImage::load_elf_with_capabilities(
                &elf_bytes,
                None,
                [None, None, None, None],
                (!intl_data.is_empty()).then_some(intl_data),
                (!tz_data.is_empty()).then_some(tz_data.as_slice()),
                HOST_CAP_ALL,
            )
            .context("packing whole-program Slot 0 unikernel ELF + FSI1/FSTZ1")?,
        );
        let slot0_sha = hex_encode(&kernel.slot0_sha256);
        let canonical_input = fs::canonicalize(input)
            .with_context(|| format!("canonicalizing {}", input.display()))?;
        let l1_gc_opt_flags = gc_cfg.opt_flags
            & (offscript_unikernel_abi::GC_OPT_COMPACT_BEFORE_L1
                | offscript_unikernel_abi::GC_OPT_PRECOMMIT_L1_NURSERY);

        let mut key_hasher = Sha256::new();
        key_hasher.update(b"offscript-vm-whole-v2\0");
        key_hasher.update(CACHE_FORMAT_VERSION.to_le_bytes());
        // Unlike split images, these have no separate runtime manifest.
        // Recompile after compiler/runtime changes even if the ELF is unchanged.
        key_hasher.update(env!("OFFSCRIPT_RUNTIME_BUILD_ID").as_bytes());
        key_hasher.update(elf_sha.as_bytes());
        key_hasher.update([
            u8::from(mode_js),
            u8::from(legacy_linear_memory),
            u8::from(crate::tier2::whole_program_enabled()),
        ]);
        key_hasher.update(crate::tier2::heat_threshold().to_le_bytes());
        key_hasher.update(canonical_input.to_string_lossy().as_bytes());
        let cwasm_tag = hex_encode(&key_hasher.clone().finalize())[..16].to_owned();
        key_hasher.update(gc_cfg.target_heap_bytes.to_le_bytes());
        key_hasher.update(gc_cfg.nursery_bytes.to_le_bytes());
        key_hasher.update(l1_gc_opt_flags.to_le_bytes());
        let l1_tag = hex_encode(&key_hasher.finalize())[..16].to_owned();
        let cwasm_path = base_dir.join(format!("whole-{cwasm_tag}.cwasm"));
        let tier2_path = base_dir.join(format!("whole-{cwasm_tag}.tier2"));
        let l1_path = base_dir.join(format!("whole-{l1_tag}.l1.snap"));
        let meta_path = base_dir.join(format!("whole-{l1_tag}.meta.json"));

        if let Ok(meta_bytes) = fs::read(&meta_path)
            && let Ok(meta) = serde_json::from_slice::<WholeProgramCacheMeta>(&meta_bytes)
            && meta.format_version == CACHE_FORMAT_VERSION
            && meta.elf_sha256 == elf_sha
            && meta.slot0_sha256 == slot0_sha
            && meta.legacy_linear_memory == legacy_linear_memory
            && meta.gc_heap_target_bytes == gc_cfg.target_heap_bytes
            && meta.gc_nursery_bytes == gc_cfg.nursery_bytes
            && meta.l1_gc_opt_flags == l1_gc_opt_flags
            && !meta.source_hashes.is_empty()
            && meta.source_hashes.iter().all(|(p, h)| {
                fs::read(p)
                    .map(|b| hex_encode(&sha256_bytes(&b)) == *h)
                    .unwrap_or(false)
            })
            && let (Ok(whole_cwasm), Ok(l1_bytes)) = (fs::read(&cwasm_path), fs::read(&l1_path))
            && hex_encode(&sha256_bytes(&whole_cwasm)) == meta.cwasm_sha256
            && let Ok(l1_layer) = SnapshotLayer::from_bytes(&l1_bytes)
        {
            if crate::tier2::whole_program_enabled()
                && let Ok(t2_bytes) = fs::read(&tier2_path)
            {
                let _ = crate::tier2::load_templates_sidecar(&t2_bytes);
            }
            let (slot1, cwasm_sha256) = shared_slot1(&whole_cwasm)?;
            let cwasm_len = whole_cwasm.len();
            drop(whole_cwasm);
            let template = Arc::new(
                MaterializedSnapshot::from_layers(&l1_layer, &[])
                    .context("materializing cached whole-program L1 memfd CoW template")?,
            );
            return Ok(ServeImage {
                kvm,
                kernel,
                template,
                slot1,
                cwasm_len,
                cwasm_sha256,
                handler_kind: meta.handler_kind,
                variant_http: meta.variant_http,
                l1_pages: l1_layer.pages.len(),
                gc_heap_initial_bytes: meta.gc_heap_initial_bytes,
            });
        }

        crate::set_wat_text(false);
        let raw = fs::read_to_string(&canonical_input)
            .with_context(|| format!("reading {}", canonical_input.display()))?;
        let is_ts = is_ts_path(&canonical_input);
        if is_ts && !mode_js {
            bail!(
                "TypeScript input {} requires --mode js for ES2025+ VM serving",
                input.display()
            );
        }

        let (wasm, handler_kind, variant_http, source_paths) = if !is_ts {
            let (is_module, exports_default, calls_serve, kind) = inspect_module_entry_kind(&raw)?;
            if (is_module || exports_default) && kind == HandlerKind::Http {
                if let Some((artifact, paths)) =
                    crate::module_bundle::try_compile_whole_http_vm(&canonical_input)
                        .context("compiling whole-program Variant::Http ES module graph")?
                {
                    (artifact.wasm, HandlerKind::Http, true, paths)
                } else if is_module {
                    let lazy = if can_use_lazy_vm_request_for_module_entry(&canonical_input, &raw) {
                        "true"
                    } else {
                        "false"
                    };
                    let vm_prelude = format!("{VM_HTTP_PRELUDE}{VM_HTTP_MODULE_PRELUDE}");
                    let vm_epilogue =
                        VM_HTTP_EPILOGUE.replacen("__OFFSCRIPT_VM_LAZY_REQUEST__", lazy, 1);
                    let (artifact, paths) = crate::module_bundle::compile_whole_vm_module(
                        &canonical_input,
                        &vm_prelude,
                        &vm_epilogue,
                        exports_default,
                    )
                    .context("compiling whole-program ES module graph for vm serve")?;
                    (artifact.wasm, HandlerKind::Http, false, paths)
                } else {
                    let (js_source, kind) = analyze_and_prepare_http_source(&raw, true);
                    let artifact = crate::compile_whole_vm_script(
                        &js_source,
                        crate::JavascriptOptions {
                            host_fetch: true,
                            ..Default::default()
                        },
                        &crate::TypeHints::default(),
                    )
                    .context("compiling whole-program JS script for vm serve")?;
                    (artifact.wasm, kind, false, vec![canonical_input.clone()])
                }
            } else if is_module {
                let vm_prelude = format!("{VM_HTTP_PRELUDE}{VM_HTTP_MODULE_PRELUDE}");
                let vm_epilogue =
                    VM_HTTP_EPILOGUE.replacen("__OFFSCRIPT_VM_LAZY_REQUEST__", "false", 1);
                let (artifact, paths) = crate::module_bundle::compile_whole_vm_module(
                    &canonical_input,
                    &vm_prelude,
                    &vm_epilogue,
                    false,
                )
                .context("compiling whole-program ES module graph for vm serve")?;
                (artifact.wasm, kind, false, paths)
            } else if kind == HandlerKind::Http
                && calls_serve
                && crate::http::guest::variant_http_source_eligible(&raw, true)
            {
                let artifact = crate::http::guest::compile_for_vm(&raw)
                    .context("compiling whole-program Variant::Http JS script for vm serve")?;
                (artifact.wasm, HandlerKind::Http, true, vec![canonical_input.clone()])
            } else {
                let (js_source, kind) = analyze_and_prepare_http_source(&raw, true);
                let artifact = crate::compile_whole_vm_script(
                    &js_source,
                    crate::JavascriptOptions {
                        host_fetch: true,
                        ..Default::default()
                    },
                    &crate::TypeHints::default(),
                )
                .context("compiling whole-program JS script for vm serve")?;
                (artifact.wasm, kind, false, vec![canonical_input.clone()])
            }
        } else {
            let (js, hints) =
                crate::checked_javascript_with_node_compat_and_hints(&raw, true, false)
                    .with_context(|| format!("type-checking {}", input.display()))?;
            let (ts_mod, ts_def, ts_serve, ts_kind) = inspect_module_entry_kind(&js)?;
            if !ts_mod
                && !ts_def
                && ts_serve
                && ts_kind == HandlerKind::Http
                && crate::http::guest::variant_http_source_eligible(&js, true)
            {
                let artifact = crate::http::guest::compile_for_vm(&js)
                    .context("compiling whole-program Variant::Http TS script for vm serve")?;
                (artifact.wasm, HandlerKind::Http, true, vec![canonical_input.clone()])
            } else {
                let (js_source, kind) = analyze_and_prepare_http_source(&js, true);
                let artifact = crate::compile_whole_vm_script(
                    &js_source,
                    crate::JavascriptOptions {
                        host_fetch: true,
                        ..Default::default()
                    },
                    &hints,
                )
                .context("compiling whole-program TS script for vm serve")?;
                (artifact.wasm, kind, false, vec![canonical_input.clone()])
            }
        };

        let gc_heap_initial_bytes = DEFAULT_GC_HEAP_BYTES;
        let whole_cwasm =
            precompile_for_unikernel_opts(&wasm, gc_heap_initial_bytes, !legacy_linear_memory)
                .context("precompiling whole-program .cwasm for unikernel")?;
        drop(wasm);
        let (slot1, cwasm_sha256) = shared_slot1(&whole_cwasm)?;
        let cwasm_len = whole_cwasm.len();
        let slot1_target = Slot1Target::Shared {
            mapping: slot1.clone(),
            cwasm_len,
            sha256: cwasm_sha256,
        };
        let mut req = default_offscript_run_request();
        if legacy_linear_memory {
            req.extra_flags |= offscript_unikernel_abi::FLAG_LEGACY_LINEAR_MEMORY;
        }
        let (l1_layer, _) = WarmVm::capture_l1_direct(
            &kvm,
            &kernel,
            slot1_target,
            &req,
            true,
            Some((gc_cfg.target_heap_bytes, gc_cfg.nursery_bytes, gc_cfg.opt_flags)),
        )
        .context("capturing direct whole-program L1 Post-$init checkpoint")?;

        // Persist whole-program .cwasm + zstd L1 snapshot into cache_dir.
        fs::create_dir_all(&base_dir)
            .with_context(|| format!("creating cache dir {}", base_dir.display()))?;
        let l1_bytes_zstd = l1_layer
            .to_bytes(true)
            .context("compressing whole-program L1 snapshot with zstd")?;
        let mut source_hashes = Vec::with_capacity(source_paths.len());
        for p in &source_paths {
            if let Ok(bytes) = fs::read(p) {
                source_hashes.push((p.to_string_lossy().into_owned(), hex_encode(&sha256_bytes(&bytes))));
            }
        }
        source_hashes.sort();
        source_hashes.dedup();
        let meta = WholeProgramCacheMeta {
            format_version: CACHE_FORMAT_VERSION,
            elf_sha256: elf_sha,
            slot0_sha256: slot0_sha,
            cwasm_sha256: hex_encode(&cwasm_sha256),
            legacy_linear_memory,
            handler_kind,
            variant_http,
            gc_heap_initial_bytes,
            gc_heap_target_bytes: gc_cfg.target_heap_bytes,
            gc_nursery_bytes: gc_cfg.nursery_bytes,
            l1_gc_opt_flags,
            source_hashes,
        };
        write_atomic(&cwasm_path, &whole_cwasm)?;
        if let Some(uid) = crate::tier2::take_last_whole_unit_uid()
            && let Ok(Some(sidecar)) = crate::tier2::save_templates_sidecar(uid)
        {
            let _ = write_atomic(&tier2_path, &sidecar);
        }
        write_atomic(&l1_path, &l1_bytes_zstd)?;
        write_atomic(&meta_path, &serde_json::to_vec_pretty(&meta)?)?;
        drop(whole_cwasm);

        let template = Arc::new(
            MaterializedSnapshot::from_layers(&l1_layer, &[])
                .context("materializing whole-program L1 memfd CoW template")?,
        );
        Ok(ServeImage {
            kvm,
            kernel,
            template,
            slot1,
            cwasm_len,
            cwasm_sha256,
            handler_kind,
            variant_http,
            l1_pages: l1_layer.pages.len(),
            gc_heap_initial_bytes,
        })
    }

    /// Prepare the L0 cache, the L1 template and the shared Slot 1 image.
    fn prepare_image(
        input: &Path,
        mode_js: bool,
        whole_program: bool,
        legacy_linear_memory: bool,
        prewarm_opts: &PrewarmOptions,
        module_base_dir: Option<PathBuf>,
        gc_cfg: GcRuntimeConfig,
    ) -> Result<ServeImage> {
        let open_kvm = || offscript_unikernel_vmm::ring_backend::open_kvm()
            .context("opening /dev/kvm for VM workers");
        if whole_program {
            match prepare_whole_program_image(
                open_kvm()?,
                input,
                mode_js,
                legacy_linear_memory,
                prewarm_opts,
                gc_cfg,
            ) {
                Err(error) if error.is::<crate::module_bundle::NeedsDynamicRuntime>() => {
                    // Linked units share a runtime with eval's compiler and
                    // preserve the caller's lexical environment.
                    eprintln!("offscript vm serve: {error:#}, using a split image");
                }
                result => return result,
            }
        }
        let kvm = open_kvm()?;
        if is_uksnap_path(input) {
            let bundle = UksnapBundle::read_from_file(input)?;
            ensure!(
                bundle.meta.request_loop,
                ".uksnap {} was not captured with a request handler",
                input.display()
            );
            let cache = load_or_prewarm(prewarm_opts, None)?;
            ensure!(
                cache.manifest.slot0_sha256 == bundle.meta.slot0_sha256,
                ".uksnap Slot 0 SHA-256 mismatch with cached L0; run `offscript vm prewarm` or rebuild snapshot"
            );
            let template = Arc::new(
                MaterializedSnapshot::from_layers(&cache.l0_layer, &[&bundle.l1_layer])
                    .context("materializing [L0 + L1] memfd CoW template")?,
            );
            let (slot1, cwasm_sha256) = shared_slot1(&bundle.unit_cwasm)?;
            return Ok(ServeImage {
                kvm,
                kernel: cache.kernel,
                template,
                slot1,
                cwasm_len: bundle.unit_cwasm.len(),
                cwasm_sha256,
                handler_kind: bundle.meta.handler_kind,
                variant_http: false,
                l1_pages: bundle.l1_layer.pages.len(),
                gc_heap_initial_bytes: bundle.meta.gc_heap_initial_bytes,
            });
        }

        let rt_id = current_script_runtime_id()?;
        let cache = load_or_prewarm(prewarm_opts, Some(&rt_id))?;
        let prepared = load_and_prepare_js_source(input, mode_js, true)?;
        let (unit_cwasm, _, _) = compile_unit_to_cwasm(&prepared)?;
        let (slot1, cwasm_sha256) = shared_slot1(&unit_cwasm)?;
        let cwasm_len = unit_cwasm.len();
        drop(unit_cwasm);
        let gc_heap_initial_bytes = cache.manifest.gc_heap_initial_bytes;
        let slot1_target = Slot1Target::Shared { mapping: slot1.clone(), cwasm_len, sha256: cwasm_sha256 };
        let cpuid = offscript_unikernel_vmm::ring_backend::supported_cpuid(&kvm)?;
        let mut builder = WarmVm::restore_pooled(
            &kvm,
            &cpuid,
            &cache.kernel,
            &cache.l0_template,
            &[],
            Some(slot1_target),
            fresh_rng_seed(),
            1,
        )
        .context("booting L0 builder VM for server L1 template")?;
        builder.set_dynamic_backend(Some(dynamic_backend(gc_heap_initial_bytes, module_base_dir)));
        builder.set_gc_runtime_config(
            gc_cfg.target_heap_bytes,
            gc_cfg.nursery_bytes,
            gc_cfg.opt_flags,
        );
        let req = default_offscript_run_request();
        let (l1_layer, _) = builder
            .run_to_l1_checkpoint(&req, cache.l0_sha256, true)
            .context("capturing L1 Post-$init server checkpoint")?;
        drop(builder);
        let template = Arc::new(
            MaterializedSnapshot::from_layers(&cache.l0_layer, &[&l1_layer])
                .context("materializing server [L0 + L1] memfd CoW template")?,
        );
        Ok(ServeImage {
            kvm,
            kernel: cache.kernel,
            template,
            slot1,
            cwasm_len,
            cwasm_sha256,
            handler_kind: prepared.handler_kind,
            variant_http: false,
            l1_pages: l1_layer.pages.len(),
            gc_heap_initial_bytes,
        })
    }

    impl VmHttpServer {
        /// Start `opts.workers` pinned `vm-worker-N` threads. Each binds its
        /// own `SO_REUSEPORT` listener (the kernel spreads connections over
        /// them), runs a current-thread runtime, and runs its warm microVM on
        /// that thread: no thread hop between a socket and its vCPU. A
        /// stateful HTTP worker runs the requests its connections have ready
        /// together in one turn ([`batch_runner`]); other workers run each
        /// one inline in its connection's future.
        pub async fn start(opts: &VmServeOptions) -> Result<Self> {
            ensure!(opts.workers > 0, "--workers must be positive");
            let t_start = Instant::now();
            let prewarm_opts = PrewarmOptions {
                cache_dir: opts.cache_dir.clone(),
                unikernel_elf: opts.unikernel_elf.clone(),
            };
            let input = opts.input.clone();
            let module_base_dir = input.parent().map(|p| p.to_path_buf());
            let builder_base_dir = module_base_dir.clone();
            let mode_js = opts.mode_js;
            let whole_program = opts.whole_program;
            let legacy_linear_memory = opts.legacy_linear_memory;
            let workers = opts.workers;
            let stateless_reset = opts.stateless_reset;
            let epoch_reset = if stateless_reset { None } else { opts.epoch_reset };
            let gc_cfg = opts.resolved_gc_config();

            // Compile and capture on a blocking thread so we never stall the
            // caller's executor or blow its stack.
            let image = Arc::new(
                tokio::task::spawn_blocking(move || {
                    prepare_image(
                        &input,
                        mode_js,
                        whole_program,
                        legacy_linear_memory,
                        &prewarm_opts,
                        builder_base_dir,
                        gc_cfg,
                    )
                })
                .await??,
            );

            // Worker 0 resolves the address (port 0 picks one); the others
            // join it. A single worker needs no `SO_REUSEPORT`, so a busy
            // port still fails to bind.
            let backlog = opts.queue_capacity.clamp(128, i32::MAX as usize) as u32;
            let reuseport = workers > 1;
            let first = bind_listener(opts.listen, backlog, reuseport)?;
            let address = first.local_addr()?;
            let mut listeners = vec![first];
            for _ in 1..workers {
                listeners.push(bind_listener(address, backlog, reuseport)?);
            }

            let counters = Arc::new(VmCounters::new(workers));
            let (stop, stop_rx) = watch::channel(false);
            let cpus = allowed_cpus();
            let mut worker_threads = Vec::with_capacity(workers);
            let mut ready = Vec::with_capacity(workers);
            for (index, listener) in listeners.into_iter().enumerate() {
                let (ready_tx, ready_rx) = oneshot::channel::<Result<()>>();
                ready.push(ready_rx);
                let image = image.clone();
                let counters = counters.clone();
                let stop_rx = stop_rx.clone();
                let base_dir = module_base_dir.clone();
                let pin_cpu = (!cpus.is_empty()).then(|| cpus[index % cpus.len()]);
                let thread = crate::guest_thread_builder()
                    .name(format!("vm-worker-{index}"))
                    .spawn(move || {
                        if let Some(cpu) = pin_cpu {
                            pin_current_thread(cpu);
                        }
                        let started = (|| -> Result<_> {
                            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
                            let cpuid = offscript_unikernel_vmm::ring_backend::supported_cpuid(&image.kvm)?;
                            let mut vm = WarmVm::restore_pooled(
                                &image.kvm,
                                &cpuid,
                                &image.kernel,
                                &image.template,
                                &[],
                                Some(image.slot1()),
                                fresh_rng_seed(),
                                index as u64 + 10,
                            )?;
                            let mut backend = dynamic_backend(image.gc_heap_initial_bytes, base_dir);
                            backend.set_legacy_linear_memory(legacy_linear_memory);
                            vm.set_dynamic_backend(Some(backend));
                            vm.set_gc_runtime_config(
                                gc_cfg.target_heap_bytes,
                                gc_cfg.nursery_bytes,
                                gc_cfg.opt_flags,
                            );
                            let listener = {
                                let _guard = rt.enter();
                                tokio::net::TcpListener::from_std(listener)?
                            };
                            Ok((rt, vm, listener))
                        })();
                        let (rt, vm, listener) = match started {
                            Ok(parts) => {
                                let _ = ready_tx.send(Ok(()));
                                parts
                            }
                            Err(e) => {
                                let _ = ready_tx.send(Err(e));
                                return;
                            }
                        };
                        let l1_gc = vm.gc_telemetry();
                        let allow_batching = image.handler_kind == HandlerKind::Http
                            && !stateless_reset
                            && epoch_reset != Some(1);
                        let worker = Rc::new(Worker {
                            vm: RefCell::new(vm),
                            turn: Arc::new(tokio::sync::Semaphore::new(1)),
                            template: image.template.clone(),
                            handler_kind: image.handler_kind,
                            variant_http: image.variant_http,
                            stateless_reset,
                            epoch_reset,
                            l1_gc_minors: l1_gc.minor_collections,
                            l1_gc_fulls: l1_gc.full_collections,
                            epoch_requests: Cell::new(0),
                            epoch_last_minors: Cell::new(l1_gc.minor_collections),
                            epoch_last_fulls: Cell::new(l1_gc.full_collections),
                            counters,
                            index,
                            client: OnceCell::new(),
                            batching: allow_batching,
                            queue: RefCell::new(VecDeque::new()),
                            queued: Notify::new(),
                            batch_backoff: Cell::new(0),
                            batch_hot: Cell::new(false),
                            connections: Cell::new(0),
                        });
                        let local = tokio::task::LocalSet::new();
                        if worker.batching {
                            local.spawn_local(batch_runner(worker.clone()));
                        }
                        local.block_on(&rt, accept_loop(worker.clone(), listener, stop_rx));
                        {
                            // Connection tasks own sockets registered with `rt`.
                            let _guard = rt.enter();
                            drop(local);
                        }
                        let _ = worker.vm.borrow_mut().shutdown();
                        // The VM maps the kernel's Slot 0 by address: drop it
                        // before the image that owns that mapping.
                        drop(worker);
                        drop(image);
                    })
                    .with_context(|| format!("spawning vm-worker-{index}"))?;
                worker_threads.push(thread);
            }
            let image_meta = (image.handler_kind, image.variant_http, image.l1_pages);
            drop(image);

            let mut failure = None;
            for (i, rx) in ready.into_iter().enumerate() {
                let res = match rx.await {
                    Ok(res) => res.with_context(|| format!("initializing vm-worker-{i}")),
                    Err(_) => Err(anyhow::anyhow!("vm-worker-{i} exited before ready")),
                };
                if let Err(e) = res {
                    failure.get_or_insert(e);
                }
            }
            let server = Self {
                address,
                handler_kind: image_meta.0,
                variant_http: image_meta.1,
                workers,
                stateless_reset,
                spsc: false,
                startup_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                l1_pages: image_meta.2,
                stop,
                worker_threads,
                counters,
            };
            if let Some(e) = failure {
                let _ = server.shutdown().await;
                return Err(e);
            }
            Ok(server)
        }

        pub fn stats(&self) -> VmServerStats {
            self.counters.snapshot(self.workers, self.stateless_reset)
        }

        pub async fn shutdown(self) -> Result<VmServerStats> {
            let _ = self.stop.send(true);
            let threads = self.worker_threads;
            tokio::task::spawn_blocking(move || {
                for t in threads {
                    let _ = t.join();
                }
            })
            .await?;
            Ok(self.counters.snapshot(self.workers, self.stateless_reset))
        }
    }

    fn bind_listener(addr: SocketAddr, backlog: u32, reuseport: bool) -> Result<std::net::TcpListener> {
        let socket = if addr.is_ipv4() {
            tokio::net::TcpSocket::new_v4()
        } else {
            tokio::net::TcpSocket::new_v6()
        }?;
        socket.set_reuseaddr(true)?;
        if reuseport {
            socket.set_reuseport(true)?;
        }
        socket.bind(addr).with_context(|| format!("binding HTTP listener on {addr}"))?;
        Ok(socket.listen(backlog)?.into_std()?)
    }

    pub fn run_serve_cli(opts: VmServeOptions) -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()?
            .block_on(async move {
                let server = VmHttpServer::start(&opts).await?;
                eprintln!(
                    "Listening on http://{} ({} pinned microVM worker(s), SO_REUSEPORT, mode={:?}, variant_http={}, stateless_reset={}, L1={} pages, startup={:.1} ms)",
                    server.address,
                    server.workers,
                    server.handler_kind,
                    server.variant_http,
                    server.stateless_reset,
                    server.l1_pages,
                    server.startup_ms,
                );
                #[cfg(unix)]
                {
                    let mut term = tokio::signal::unix::signal(
                        tokio::signal::unix::SignalKind::terminate(),
                    )?;
                    tokio::select! {
                        r = tokio::signal::ctrl_c() => { r?; }
                        _ = term.recv() => {}
                    }
                }
                #[cfg(not(unix))]
                tokio::signal::ctrl_c().await?;
                let stats = server.shutdown().await?;
                let avg_us = if stats.requests > 0 {
                    stats.total_kvm_run_us as f64 / stats.requests as f64
                } else {
                    0.0
                };
                let avg_reset_us = if stats.resets > 0 {
                    stats.total_reset_us as f64 / stats.resets as f64
                } else {
                    0.0
                };
                eprintln!(
                    "VM server stopped: requests={} errors={} avg_kvm_run={:.1} us exits={} resets={} avg_reset={:.1} us batches={} batched_requests={} gc_minors={} gc_fulls={} fallback_gc_resets={}",
                    stats.requests,
                    stats.errors,
                    avg_us,
                    stats.total_exits,
                    stats.resets,
                    avg_reset_us,
                    stats.batches,
                    stats.batched_requests,
                    stats.gc_minors,
                    stats.gc_fulls,
                    stats.fallback_gc_resets,
                );
                Ok(())
            })
    }
    #[cfg(test)]
    mod framing_tests {
        use super::*;

        #[test]
        fn http_bridge_framing_and_lazy_url_guard() {
            for (host, pq) in [
                ("127.0.0.1:8080", "/lookup?k=item-7"),
                ("example.com", "/a/b.c/%7Ex?q=1&r=a/b:c@d|e"),
                ("api-1.internal:0", "/"),
                ("localhost", "/x?"),
            ] {
                assert!(is_canonical_http_url(host, pq), "{host}{pq} should be canonical");
            }
            for (host, pq) in [
                ("Example.com", "/"),
                ("example.com:80", "/"),
                ("example.com:", "/"),
                ("example.com:08080", "/"),
                ("127.1", "/"),
                ("127.0.0.01", "/"),
                ("10.0.0.256", "/"),
                ("a..b", "/"),
                ("xn--nxasmq6b.com", "/"),
                ("user@host", "/"),
                ("[::1]:8080", "/"),
                ("h", "/a/../b"),
                ("h", "/a/./b"),
                ("h", "/a/%2E%2e/b"),
                ("h", "/a/.%2e"),
                ("h", "/a b"),
                ("h", "/a\\b"),
                ("h", "/a{b}"),
                ("h", "/q?x='1'"),
                ("h", "/q?x=\"1\""),
                ("h", "/caf\u{e9}"),
                ("h", "*"),
            ] {
                assert!(!is_canonical_http_url(host, pq), "{host}{pq} must not be canonical");
            }
            assert!(is_verbatim_method("GET") && is_verbatim_method("PATCH") && is_verbatim_method("PROPFIND"));
            assert!(!is_verbatim_method("get") && !is_verbatim_method("Delete") && !is_verbatim_method("TRACE"));

            let mut headers = hyper::HeaderMap::new();
            headers.insert("x-a", HeaderValue::from_static("v\tw"));
            headers.append("x-a", HeaderValue::from_static("2"));
            let ing = encode_http_ingress("POST", "h:1", "/p?q", &headers, b"a\n\nb");
            assert_eq!(ing, b"LPOST\thttp://h:1/p?q\nx-a\tv\tw\nx-a\t2\n\na\n\nb");
            assert!(encode_http_ingress("GET", "H", "/", &headers, b"").starts_with(b"EGET\thttp://H/\n"));

            let resp = decode_http_response(
                Bytes::from_static(b"201\ncontent-type\ttext/plain\nx-a\tv\tw\n\nbody\n\nmore"),
                HandlerKind::Http,
            );
            assert_eq!(resp.status(), 201);
            assert_eq!(resp.headers()["x-a"], "v\tw");
            assert_eq!(resp.headers()["content-type"], "text/plain");
            let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
            let body = rt.block_on(resp.into_body().collect()).unwrap().to_bytes();
            assert_eq!(&body[..], b"body\n\nmore");
            let empty = decode_http_response(Bytes::from_static(b"204\nx-e\t1\n\n"), HandlerKind::Http);
            assert_eq!((empty.status().as_u16(), empty.headers()["x-e"].to_str().unwrap()), (204, "1"));
            let raw = decode_http_response(Bytes::from_static(b"not-a-status\nx"), HandlerKind::Http);
            assert_eq!(raw.status(), 200);
        }

        fn queued(method: &str, uri: &str, body: &'static [u8]) -> Queued {
            let req = Request::builder()
                .method(method)
                .uri(uri)
                .header("host", "h:1")
                .body(())
                .unwrap();
            let (parts, ()) = req.into_parts();
            Queued { parts, body: Bytes::from_static(body), reply: oneshot::channel().0 }
        }

        #[test]
        fn batch_framing_round_trip() {
            // `M` + 7-digit length + `L`/`E` request each; a byte body ends the prefix.
            let batch = [
                queued("GET", "/a", b""),
                queued("POST", "/b?x=1", b"hi"),
                queued("POST", "/bin", b"\xff\x00"),
                queued("GET", "/after", b""),
            ];
            let mut scratch = Vec::new();
            assert_eq!(encode_batch(&mut scratch, &batch), 2);
            let a = b"LGET\thttp://h:1/a\nhost\th:1\n\n";
            let b = b"LPOST\thttp://h:1/b?x=1\nhost\th:1\n\nhi";
            let mut want = b"M".to_vec();
            want.extend_from_slice(format!("{:07}", a.len()).as_bytes());
            want.extend_from_slice(a);
            want.extend_from_slice(format!("{:07}", b.len()).as_bytes());
            want.extend_from_slice(b);
            assert_eq!(scratch, want);
            assert_eq!(encode_batch(&mut scratch, &batch[2..]), 0);
            assert_eq!(scratch, b"M");

            // Reply lengths are UTF-16 units over UTF-8 bytes, each reply followed by `\n`.
            let r1 = "200\n\nhé";
            let r2 = "201\nx\ty\n\n😀!";
            let body = format!("{r1}\n{r2}\n");
            let lens = format!("{},{}", r1.encode_utf16().count(), r2.encode_utf16().count());
            let header = format!("x-offscript-batch\t2+;{lens}\n");
            let (done, in_flight, l) = parse_batch_header(header.as_bytes()).unwrap();
            assert_eq!((done, in_flight), (2, true));
            let reply = BatchReply { header: Bytes::from(header.clone()), body: Bytes::from(body) };
            let mut out = Vec::new();
            split_batch_reply(&reply, l, done, &mut out).unwrap();
            assert_eq!(out, [Bytes::from(r1), Bytes::from(r2)]);
            assert_eq!(parse_batch_header(b"x-offscript-batch\t0;"), Some((0, false, &b""[..])));
            assert!(parse_batch_header(b"content-type\ttext/plain").is_none());
            // A short body or a missing separator is malformed.
            let mut out = Vec::new();
            let cut = BatchReply { header: reply.header.clone(), body: reply.body.slice(..reply.body.len() - 2) };
            assert!(split_batch_reply(&cut, l, done, &mut out).is_none());
            assert_eq!(utf8_len_of_utf16_units("a😀é".as_bytes(), 4), Some(7));
            assert_eq!(utf8_len_of_utf16_units(b"abc", 4), None);
        }
    }
}

// ---------------------------------------------------------------------------
// Top-Level CLI Dispatch (`offscript vm <prewarm|snapshot|run|serve>`)
// ---------------------------------------------------------------------------

pub fn run_cli(mut args: impl Iterator<Item = String>) -> Result<()> {
    let Some(subcmd) = args.next() else {
        print!("{VM_HELP}");
        return Ok(());
    };
    if matches!(subcmd.as_str(), "--help" | "-h" | "help") {
        print!("{VM_HELP}");
        return Ok(());
    }
    let rest: Vec<String> = args.collect();
    if rest
        .iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a == "--help" || a == "-h")
    {
        print!("{VM_HELP}");
        return Ok(());
    }

    match subcmd.as_str() {
        "prewarm" => {
            let mut opts = PrewarmOptions::default();
            let mut force = false;
            let mut node_compat = false;
            let mut it = rest.into_iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--cache-dir" => {
                        opts.cache_dir = Some(PathBuf::from(
                            it.next().context("--cache-dir requires a path")?,
                        ));
                    }
                    "--unikernel-elf" => {
                        opts.unikernel_elf = Some(PathBuf::from(
                            it.next().context("--unikernel-elf requires a path")?,
                        ));
                    }
                    "--node-compat" => node_compat = true,
                    "--force" => force = true,
                    other => bail!("unexpected argument to `vm prewarm`: {other}"),
                }
            }
            let rep = prewarm_variant(&opts, force, node_compat)?;
            if rep.reused_cache {
                println!(
                    "Unikernel L0 cache already warm at {} (runtime_id={}):\n  \
                     offscript-unikernel: {:.1} KiB ({})\n  \
                     runtime.cwasm:       {:.1} KiB\n  \
                     regex_engine.cwasm:  {:.1} KiB\n  \
                     es2025-base.snap:    {:.1} KiB zstd ({} pages)\n  \
                     verified in {:.1} ms",
                    rep.cache_dir.display(),
                    rep.runtime_id,
                    rep.elf_bytes as f64 / 1024.0,
                    rep.elf_path.display(),
                    rep.runtime_cwasm_bytes as f64 / 1024.0,
                    rep.regex_cwasm_bytes as f64 / 1024.0,
                    rep.l0_snap_bytes as f64 / 1024.0,
                    rep.l0_pages,
                    rep.total_ms,
                );
            } else {
                println!(
                    "Prewarmed unikernel L0 cache at {} (runtime_id={}):\n  \
                     offscript-unikernel: {:.1} KiB ({})\n  \
                     runtime.wasm:        {:.1} KiB (build {:.1} ms)\n  \
                     runtime.cwasm:       {:.1} KiB\n  \
                     regex_engine.cwasm:  {:.1} KiB (precompile {:.1} ms)\n  \
                     es2025-base.snap:    {:.1} KiB zstd ({} pages, capture {:.1} ms)\n  \
                     total:               {:.1} ms",
                    rep.cache_dir.display(),
                    rep.runtime_id,
                    rep.elf_bytes as f64 / 1024.0,
                    rep.elf_path.display(),
                    rep.runtime_wasm_bytes as f64 / 1024.0,
                    rep.build_runtime_ms,
                    rep.runtime_cwasm_bytes as f64 / 1024.0,
                    rep.regex_cwasm_bytes as f64 / 1024.0,
                    rep.precompile_ms,
                    rep.l0_snap_bytes as f64 / 1024.0,
                    rep.l0_pages,
                    rep.capture_l0_ms,
                    rep.total_ms,
                );
            }
            Ok(())
        }
        "snapshot" => {
            let mut input: Option<PathBuf> = None;
            let mut output: Option<PathBuf> = None;
            let mut mode_js = false;
            let mut force_http = false;
            let mut cache_dir: Option<PathBuf> = None;
            let mut unikernel_elf: Option<PathBuf> = None;
            let mut it = rest.into_iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "-o" | "--output" => {
                        output = Some(PathBuf::from(it.next().context("-o requires a path")?));
                    }
                    "--mode" => {
                        let m = it.next().context("--mode requires js")?;
                        ensure!(m == "js", "vm snapshot only supports --mode js");
                        mode_js = true;
                    }
                    "--http" => force_http = true,
                    "--cache-dir" => {
                        cache_dir = Some(PathBuf::from(
                            it.next().context("--cache-dir requires a path")?,
                        ));
                    }
                    "--unikernel-elf" => {
                        unikernel_elf = Some(PathBuf::from(
                            it.next().context("--unikernel-elf requires a path")?,
                        ));
                    }
                    _ if !arg.starts_with('-') && input.is_none() => {
                        input = Some(PathBuf::from(arg));
                    }
                    other => bail!("unexpected argument to `vm snapshot`: {other}"),
                }
            }
            let input = input.context("vm snapshot requires an input .js or .ts file")?;
            let output = output.unwrap_or_else(|| input.with_extension("uksnap"));
            let rep = create_snapshot(&SnapshotOptions {
                input,
                output,
                mode_js,
                force_http,
                cache_dir,
                unikernel_elf,
            })?;
            println!(
                "Wrote {} ({:.1} KiB total: unit.cwasm={:.1} KiB, L1={:.1} KiB zstd / {} pages, kind={:?}, compile={:.1} ms, aot={:.1} ms, l1={:.1} ms, total={:.1} ms)",
                rep.output.display(),
                rep.bundle_bytes as f64 / 1024.0,
                rep.unit_cwasm_bytes as f64 / 1024.0,
                rep.l1_snap_bytes as f64 / 1024.0,
                rep.l1_pages,
                rep.handler_kind,
                rep.compile_ms,
                rep.precompile_ms,
                rep.checkpoint_ms,
                rep.total_ms,
            );
            Ok(())
        }
        "run" => {
            let mut input: Option<PathBuf> = None;
            let mut mode: Option<RunMode> = None;
            let mut node_compat = false;
            let mut dir_mounts: Vec<(String, PathBuf)> = Vec::new();
            let mut env: Vec<(String, String)> = Vec::new();
            let mut guest_args: Vec<String> = Vec::new();
            let mut export: Option<String> = None;
            let mut vm_stats = false;
            let mut request: Option<String> = None;
            let mut cache_dir: Option<PathBuf> = None;
            let mut unikernel_elf: Option<PathBuf> = None;
            let mut tiered = false;
            let mut tier_threshold: Option<u32> = None;
            let mut lazy = false;
            let mut eval_tier0: Option<bool> = None;
            let mut module = false;
            let mut it = rest.into_iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--" => {
                        guest_args.extend(it);
                        break;
                    }
                    "--mode" => {
                        mode = Some(match it.next().context("--mode requires native|js")?.as_str() {
                            "native" => RunMode::Native,
                            "js" => RunMode::Js,
                            other => bail!("--mode must be native or js, got {other}"),
                        });
                    }
                    "--native" => mode = Some(RunMode::Native),
                    "--node-compat" => node_compat = true,
                    "--dir" => {
                        let spec = it.next().context("--dir requires GUEST[:HOST]")?;
                        dir_mounts.push(parse_dir_mount(&spec)?);
                    }
                    "--env" => {
                        let spec = it.next().context("--env requires KEY=VAL or KEY")?;
                        if let Some(pair) = parse_env_spec(&spec)? {
                            env.push(pair);
                        }
                    }
                    "--export" => {
                        export = Some(it.next().context("--export requires a function name")?);
                    }
                    "--vm-stats" => vm_stats = true,
                    "--request" => {
                        request = Some(it.next().context("--request requires a payload")?);
                    }
                    "--cache-dir" => {
                        cache_dir = Some(PathBuf::from(
                            it.next().context("--cache-dir requires a path")?,
                        ));
                    }
                    "--unikernel-elf" => {
                        unikernel_elf = Some(PathBuf::from(
                            it.next().context("--unikernel-elf requires a path")?,
                        ));
                    }
                    "--tiered" => tiered = true,
                    "--tier-threshold" => {
                        let raw = it
                            .next()
                            .context("--tier-threshold requires an integer or `inf`")?;
                        tier_threshold = Some(if raw.eq_ignore_ascii_case("inf") {
                            0
                        } else {
                            raw.parse::<u32>()
                                .with_context(|| format!("invalid --tier-threshold `{raw}`"))?
                        });
                    }
                    "--lazy" => lazy = true,
                    "--eval-tier0" => eval_tier0 = Some(true),
                    "--no-eval-tier0" => eval_tier0 = Some(false),
                    "--module" => module = true,
                    _ if !arg.starts_with('-') && input.is_none() => {
                        input = Some(PathBuf::from(arg));
                    }
                    other => bail!("unexpected argument to `vm run`: {other}"),
                }
            }
            let input = input.context(
                "vm run requires an input .js, .mjs, .ts, .wasm, .cwasm, or .uksnap file",
            )?;
            let res = run_vm(&VmRunOptions {
                input,
                mode,
                node_compat,
                dir_mounts,
                env,
                args: guest_args,
                export,
                vm_stats,
                request,
                cache_dir,
                unikernel_elf,
                tiered,
                tier_threshold,
                lazy,
                eval_tier0,
                module,
            })?;
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(res.stdout.as_bytes())?;
            stdout.flush()?;
            if vm_stats {
                eprintln!(
                    "[vm-stats] mode={} setup={} us kvm_run={} us dirty={} KiB demand_pf={} exits={} traps={}",
                    res.kind,
                    res.setup_us,
                    res.kvm_run_us,
                    res.dirty_kib,
                    res.demand_pfs,
                    res.exits,
                    res.trap_count,
                );
            }
            Ok(())
        }
        "serve" => {
            #[cfg(not(feature = "http"))]
            {
                let _ = rest;
                bail!(
                    "offscript vm serve requires building with both --features unikernel-vm,http"
                );
            }
            #[cfg(feature = "http")]
            {
                let mut opts = serve::VmServeOptions::default();
                let mut input: Option<PathBuf> = None;
                let mut it = rest.into_iter().peekable();
                while let Some(arg) = it.next() {
                    if let Some(val) = arg.strip_prefix("--epoch-reset=") {
                        if val == "auto" {
                            opts.epoch_reset = Some(0);
                        } else if let Ok(k) = val.parse::<u64>() {
                            ensure!(k > 0, "--epoch-reset count must be positive or `auto`");
                            opts.epoch_reset = Some(k);
                        } else {
                            bail!("invalid --epoch-reset value `{val}` (expected `auto` or positive integer)");
                        }
                        continue;
                    }
                    match arg.as_str() {
                        "--listen" => {
                            opts.listen = it
                                .next()
                                .context("--listen requires IP:PORT")?
                                .parse()
                                .context("invalid --listen socket address")?;
                        }
                        "--workers" => {
                            opts.workers = it
                                .next()
                                .context("--workers requires a count")?
                                .parse()
                                .context("invalid --workers count")?;
                            ensure!(opts.workers > 0, "--workers must be positive");
                        }
                        "--stateless-reset" => opts.stateless_reset = true,
                        "--epoch-reset" => {
                            let next_is_val = it
                                .peek()
                                .is_some_and(|s| s == "auto" || s.parse::<u64>().is_ok());
                            if next_is_val {
                                let val = it.next().unwrap();
                                if val == "auto" {
                                    opts.epoch_reset = Some(0);
                                } else {
                                    let k = val.parse::<u64>().unwrap();
                                    ensure!(k > 0, "--epoch-reset count must be positive or `auto`");
                                    opts.epoch_reset = Some(k);
                                }
                            } else {
                                opts.epoch_reset = Some(0);
                            }
                        }
                        "--gc-heap-mib" => {
                            let mib: u64 = it
                                .next()
                                .context("--gc-heap-mib requires MiB")?
                                .parse()
                                .context("invalid --gc-heap-mib value")?;
                            ensure!(mib > 0, "--gc-heap-mib must be positive");
                            opts.gc_heap_mib = Some(mib);
                        }
                        "--gc-nursery-mib" => {
                            let val = it.next().context("--gc-nursery-mib requires MiB or `full`")?;
                            if val == "full" {
                                opts.gc_nursery_bytes = Some(u32::MAX);
                            } else {
                                let mib: u32 = val
                                    .parse()
                                    .context("invalid --gc-nursery-mib value")?;
                                ensure!(mib > 0, "--gc-nursery-mib must be positive or `full`");
                                opts.gc_nursery_bytes = Some(mib.saturating_mul(1 << 20));
                            }
                        }
                        "--turn-gc" => opts.turn_boundary_gc = Some(true),
                        "--no-turn-gc" => opts.turn_boundary_gc = Some(false),
                        "--compact-l1" => opts.compact_before_l1 = Some(true),
                        "--no-compact-l1" => opts.compact_before_l1 = Some(false),
                        "--precommit-nursery" => opts.precommit_l1_nursery = Some(true),
                        "--no-precommit-nursery" => opts.precommit_l1_nursery = Some(false),
                        "--whole-program" => opts.whole_program = true,
                        "--legacy-linear-memory" => opts.legacy_linear_memory = true,
                        // Accepted for compatibility: workers no longer use the request ring.
                        "--spsc-spin-us" => {
                            opts.spsc_spin_us = it
                                .next()
                                .context("--spsc-spin-us requires microseconds")?
                                .parse()
                                .context("invalid --spsc-spin-us value")?;
                        }
                        "--mode" => {
                            let m = it.next().context("--mode requires js")?;
                            ensure!(m == "js", "vm serve only supports --mode js");
                            opts.mode_js = true;
                        }
                        "--cache-dir" => {
                            opts.cache_dir = Some(PathBuf::from(
                                it.next().context("--cache-dir requires a path")?,
                            ));
                        }
                        "--unikernel-elf" => {
                            opts.unikernel_elf = Some(PathBuf::from(
                                it.next().context("--unikernel-elf requires a path")?,
                            ));
                        }
                        _ if !arg.starts_with('-') && input.is_none() => {
                            input = Some(PathBuf::from(arg));
                        }
                        other => bail!("unexpected argument to `vm serve`: {other}"),
                    }
                }
                opts.input =
                    input.context("vm serve requires an input .js, .ts, or .uksnap file")?;
                serve::run_serve_cli(opts)
            }
        }
        other => bail!("unknown `offscript vm` subcommand `{other}`; see `offscript vm --help`"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use offscript_unikernel_vmm::snapshot::spsc::SpscConfig;
    use std::sync::OnceLock;

    struct TestCacheFixture {
        dir: PathBuf,
    }

    fn shared_test_cache() -> &'static TestCacheFixture {
        static FIX: OnceLock<TestCacheFixture> = OnceLock::new();
        FIX.get_or_init(|| {
            let dir = std::env::temp_dir()
                .join(format!("offscript_vm_unit_cache_{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("creating test cache dir");
            let rep = prewarm(
                &PrewarmOptions {
                    cache_dir: Some(dir.clone()),
                    unikernel_elf: None,
                },
                true,
            )
            .expect("prewarming L0 cache for tests");
            eprintln!(
                "Test L0 prewarm: runtime.cwasm={} KiB, regex.cwasm={} KiB, L0={} KiB zstd ({} pages), total={:.1} ms",
                rep.runtime_cwasm_bytes / 1024,
                rep.regex_cwasm_bytes / 1024,
                rep.l0_snap_bytes / 1024,
                rep.l0_pages,
                rep.total_ms,
            );
            assert!(!rep.reused_cache);
            assert!(rep.l0_snap_bytes > 10_000);
            // Second prewarm call MUST reuse cache cleanly!
            let rep2 = prewarm(
                &PrewarmOptions {
                    cache_dir: Some(dir.clone()),
                    unikernel_elf: None,
                },
                false,
            )
            .expect("reusing prewarmed cache");
            assert!(rep2.reused_cache, "expected second prewarm to hit cache");
            TestCacheFixture { dir }
        })
    }

    #[test]
    fn vm_run_native_ts_and_es2025_js_on_l0_and_uksnap_roundtrip() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("run_tests");
        fs::create_dir_all(&tmp).unwrap();

        // 1. Strict Native .ts
        let native_ts = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/loop.ts");
        let native_res = run_vm(&VmRunOptions {
            input: native_ts,
            mode: Some(RunMode::Native),
            vm_stats: true,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run native TS");
        eprintln!("vm run native TS: {native_res:?}");
        assert_eq!(native_res.stdout, "loop: 100\n");
        assert_eq!(native_res.exits, 1);

        // 2. ES2025+ .js booted directly on cached L0 CoW (0 per-app snapshot)
        let js_path = tmp.join("es2025_app.js");
        fs::write(
            &js_path,
            r#"
const m = /hello (\w+) (\d+)/.exec("hello vmcli 2026");
const total = [10, 20, 30].reduce((a, b) => a + b, 0);
Promise.resolve(total).then(v => console.log("vm-js:", m[1], m[2], v));
"#,
        )
        .unwrap();
        let js_res = run_vm(&VmRunOptions {
            input: js_path.clone(),
            vm_stats: true,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run ES2025 JS on L0");
        eprintln!("vm run ES2025 JS on L0: {js_res:?}");
        assert_eq!(js_res.stdout, "vm-js: vmcli 2026 60\n");
        assert_eq!(js_res.exits, 1);

        // 3. TypeScript with --mode js on L0
        let ts_js_path = tmp.join("checked_app.ts");
        fs::write(
            &ts_js_path,
            r#"
const nums: number[] = [1, 2, 3, 4, 5];
const sum: number = nums.reduce((a: number, b: number) => a + b, 0);
console.log("ts-js:", sum);
"#,
        )
        .unwrap();
        let ts_js_res = run_vm(&VmRunOptions {
            input: ts_js_path,
            mode: Some(RunMode::Js),
            vm_stats: true,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run TS --mode js on L0");
        assert_eq!(ts_js_res.stdout, "ts-js: 15\n");
        assert_eq!(ts_js_res.exits, 1);

        // 4. Shippable `.uksnap` bundle build + SHA-256 verification + L0+L1 run
        let snap_path = tmp.join("es2025_app.uksnap");
        let snap_rep = create_snapshot(&SnapshotOptions {
            input: js_path,
            output: snap_path.clone(),
            mode_js: false,
            force_http: false,
            cache_dir: Some(cache.dir.clone()),
            unikernel_elf: None,
        })
        .expect("vm snapshot");
        eprintln!("vm snapshot report: {snap_rep:?}");
        assert_eq!(snap_rep.handler_kind, HandlerKind::Script);
        assert!(snap_rep.bundle_bytes > 1024);

        let snap_run = run_vm(&VmRunOptions {
            input: snap_path.clone(),
            vm_stats: true,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run .uksnap");
        eprintln!("vm run .uksnap: {snap_run:?}");
        assert_eq!(snap_run.stdout, "vm-js: vmcli 2026 60\n");

        // Verify tamper detection on `.uksnap` SHA-256!
        let mut tampered = fs::read(&snap_path).unwrap();
        let mid = tampered.len() / 2;
        tampered[mid] ^= 0xff;
        assert!(
            UksnapBundle::from_bytes(&tampered).is_err(),
            "tampered .uksnap must fail SHA-256 verification"
        );

        // 5. Full Track B capabilities directly through `offscript vm run` (Intl + Temporal + Normalizer + WebCrypto + CompressionStream)
        let caps_js = tmp.join("full_caps_cli.js");
        fs::write(
            &caps_js,
            r#"
(async () => {
  const norm = "\u00e9".normalize("NFD").length;
  const nf = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).format(1234.5);
  const zdt = Temporal.Instant.from("2026-07-04T16:00:00Z").toZonedDateTimeISO("America/New_York");
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode("offscript-vm")));
  const hex4 = Array.from(digest.slice(0, 4)).map(b => b.toString(16).padStart(2, "0")).join("");
  const cs = new CompressionStream("gzip");
  const ds = new DecompressionStream("gzip");
  const raw = new TextEncoder().encode("ring0-gzip-ok");
  const compResp = new Response(new Blob([raw]).stream().pipeThrough(cs));
  const compBuf = await compResp.arrayBuffer();
  const decText = await new Response(new Blob([compBuf]).stream().pipeThrough(ds)).text();
  console.log("caps:", norm, nf, zdt.hour, zdt.offset, hex4.length, decText);
})();
"#,
        )
        .unwrap();
        let caps_run = run_vm(&VmRunOptions {
            input: caps_js,
            vm_stats: true,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run full host capabilities");
        eprintln!("vm run full capabilities: {caps_run:?}");
        assert_eq!(
            caps_run.stdout,
            "caps: 2 $1,234.50 12 -04:00 8 ring0-gzip-ok\n"
        );
    }

    #[test]
    fn vm_run_direct_wasm_artifacts_native_whole_embed_source_and_runtime_unit() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("direct_wasm_tests");
        fs::create_dir_all(&tmp).unwrap();

        // 1. Compiled Native TS -> `.wasm` -> `offscript vm run`
        let native_src = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/loop.ts"),
        )
        .unwrap();
        crate::set_wat_text(false);
        let native_art = crate::compile_native(&native_src).expect("compile_native");
        let native_wasm_path = tmp.join("loop_native.wasm");
        fs::write(&native_wasm_path, &native_art.wasm).unwrap();
        let native_res = run_vm(&VmRunOptions {
            input: native_wasm_path,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run native .wasm");
        eprintln!("vm run native .wasm: {native_res:?}");
        assert_eq!(native_res.kind, "wasm-native");
        assert_eq!(native_res.stdout, "loop: 100\n");
        assert_eq!(native_res.exits, 1);

        // 2. Compiled ES2025 JS (`--link whole` + `--embed-source`) -> `.wasm` -> `offscript vm run`
        //    Verifies Function.prototype.toString() via embedded `offscript.sources` section
        //    AND lazy Slot 0 RegExp engine linking!
        let whole_src = r#"
function addTwo(a, b) { return a + b; }
const re = /val=(\d+)/.exec("val=42")[1];
console.log("whole:", addTwo(19, 23), re, "|", addTwo.toString());
"#;
        crate::script_sources::set_embedding(true);
        let whole_art = on_large_stack(|| {
            crate::compile_javascript_with_options(whole_src, crate::JavascriptOptions::default())
        })
        .expect("compile --link whole + --embed-source");
        crate::script_sources::set_embedding(false);
        let whole_wasm_path = tmp.join("whole_embed.wasm");
        fs::write(&whole_wasm_path, &whole_art.wasm).unwrap();
        let whole_res = run_vm(&VmRunOptions {
            input: whole_wasm_path,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run whole --embed-source .wasm");
        eprintln!("vm run whole --embed-source .wasm: {whole_res:?}");
        assert_eq!(whole_res.kind, "wasm-offscript-whole");
        assert_eq!(
            whole_res.stdout,
            "whole: 42 42 | function addTwo(a, b) { return a + b; }\n"
        );

        // 3. Compiled ES2025 JS (`--link runtime`) -> `.wasm` -> `offscript vm run` on cached L0!
        let unit_art = on_large_stack(|| {
            crate::units::compile_script_with_hints(
                r#"console.log("unit-wasm:", [1, 2, 3, 4].map(x => x * x).join(","));"#,
                crate::JavascriptOptions::default(),
                &crate::TypeHints::default(),
            )
        })
        .expect("compile --link runtime unit");
        let unit_wasm_path = tmp.join("linked_unit.wasm");
        fs::write(&unit_wasm_path, &unit_art.wasm).unwrap();
        let unit_res = run_vm(&VmRunOptions {
            input: unit_wasm_path,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run --link runtime .wasm");
        eprintln!("vm run --link runtime .wasm: {unit_res:?}");
        assert_eq!(unit_res.kind, "wasm-unit-l0");
        assert_eq!(unit_res.stdout, "unit-wasm: 1,4,9,16\n");
        assert_eq!(unit_res.exits, 1);

        // 4. Standalone WASI Preview 1 `.wasm` and precompiled `.cwasm` via `offscript vm run`
        let wasi_wat = r#"
(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 64) "standalone-wasi-ok\n")
  (func (export "_start")
    (i32.store (i32.const 0) (i32.const 64))
    (i32.store (i32.const 4) (i32.const 19))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))
    (call $proc_exit (i32.const 0))
  )
)
"#;
        let wasi_wasm = wat::parse_str(wasi_wat).expect("parse WASI WAT");
        let wasi_wasm_path = tmp.join("standalone.wasm");
        fs::write(&wasi_wasm_path, &wasi_wasm).unwrap();
        let wasi_res = run_vm(&VmRunOptions {
            input: wasi_wasm_path,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run standalone .wasm");
        assert_eq!(wasi_res.kind, "wasm-wasi");
        assert_eq!(wasi_res.stdout, "standalone-wasi-ok\n");
        assert_eq!(wasi_res.exits, 1);

        let wasi_cwasm = precompile_for_unikernel(&wasi_wasm, DEFAULT_GC_HEAP_BYTES).unwrap();
        let wasi_cwasm_path = tmp.join("standalone.cwasm");
        fs::write(&wasi_cwasm_path, &wasi_cwasm).unwrap();
        let cwasm_res = run_vm(&VmRunOptions {
            input: wasi_cwasm_path,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run standalone .cwasm");
        assert_eq!(cwasm_res.kind, "cwasm");
        assert_eq!(cwasm_res.stdout, "standalone-wasi-ok\n");
        assert_eq!(cwasm_res.exits, 1);
    }

    /// A linked `--node-compat` ES module graph (`--link runtime`) run as
    /// `.wasm` on the node-compat `L0`: its `$init` compiles the embedded
    /// modules and the `node:` built-ins it imports through a backend with
    /// the node-compat options (without one it failed with status -28).
    #[test]
    fn vm_run_linked_node_esm_unit_on_node_l0() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("linked_node_esm");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let entry = tmp.join("main.js");
        fs::write(
            &entry,
            "import path from \"node:path\";\nimport { twice } from \"./lib.js\";\n\
             console.log(\"linked-esm:\", path.join(\"a\", \"..\", \"b\"), twice(21));\n",
        )
        .unwrap();
        fs::write(tmp.join("lib.js"), "export function twice(n) { return n * 2; }\n").unwrap();
        let options = crate::JavascriptOptions {
            node_compat: true,
            ..Default::default()
        };
        let art = on_large_stack(|| {
            let (graph, _) = crate::modules::bundle_native_with_options(
                &entry,
                crate::modules::Language::JavaScript,
                true,
            )?
            .context("an ES module graph")?;
            crate::module_bundle::compile_graph_linked_with_options(graph, options)
        })
        .expect("compiling the linked node-compat ES module graph");
        let unit = tmp.join("linked_node_esm.wasm");
        fs::write(&unit, &art.wasm).unwrap();
        let res = run_vm(&VmRunOptions {
            input: unit,
            node_compat: true,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run linked node-compat ES module unit");
        eprintln!("vm run linked node-compat ESM .wasm: {res:?}");
        assert_eq!(res.kind, "wasm-unit-node");
        assert_eq!(res.stdout, "linked-esm: b 42\n");
    }

    #[test]
    fn vm_run_full_node_compat_app_parity_with_host() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("node_compat_tests");
        let _ = fs::remove_dir_all(&tmp);
        let host_data = tmp.join("host_data");
        let host_ref_data = tmp.join("host_ref_data");
        let host_ref_tmp = tmp.join("host_ref_tmp");
        fs::create_dir_all(&host_data).unwrap();
        fs::create_dir_all(&host_ref_data).unwrap();
        fs::create_dir_all(&host_ref_tmp).unwrap();
        fs::write(host_data.join("seed.txt"), "hello-from-seed").unwrap();
        fs::write(host_ref_data.join("seed.txt"), "hello-from-seed").unwrap();

        let make_app = |data_prefix: &str, tmp_prefix: &str, run_fs: bool| {
            format!(
                r#"
import path from "node:path";
import {{ EventEmitter }} from "node:events";
import crypto from "node:crypto";
import zlib from "node:zlib";
import fs from "node:fs";

const DATA = {data_prefix:?};
const TMP = {tmp_prefix:?};
const RUN_FS = {run_fs};

// 1. Buffer
const b1 = Buffer.from("offscript-", "utf8");
const b2 = Buffer.from("kvm", "utf8");
const joined = Buffer.concat([b1, b2]);
console.log("buf:", joined.toString("utf8"), joined.toString("hex"), joined.toString("base64"));

// 2. process.argv, process.env, process.cwd(), process.hrtime.bigint()
const t0 = process.hrtime.bigint();
const t1 = process.hrtime.bigint();
console.log("proc:", process.argv.slice(2).join(","), process.env.FOO, typeof process.cwd(), typeof t0, t1 >= t0);

// 3. node:path
console.log("path:", path.join("/a", "b", "../c/file.txt"), path.basename("/x/y/z.js"), path.dirname("/x/y/z.js"), path.extname("app.ts"));

// 4. node:events
const ee = new EventEmitter();
const events = [];
ee.on("ping", (x) => events.push("on:" + x));
ee.once("ping", (x) => events.push("once:" + x));
ee.emit("ping", 1);
ee.emit("ping", 2);
console.log("events:", events.join("|"));

// 5. node:crypto (hash, hmac, randomBytes)
const h = crypto.createHash("sha256").update("offscript-node-compat").digest("hex");
const mac = crypto.createHmac("sha256", "secret-key").update("payload").digest("hex");
const rnd = crypto.randomBytes(16);
console.log("crypto:", h, mac, rnd.length, rnd.some((b) => b !== 0));

// 6. node:zlib (gzip + brotli roundtrip)
const raw = Buffer.from("the quick brown fox jumps over the lazy dog ".repeat(8));
const gz = zlib.gzipSync(raw);
const ungz = zlib.gunzipSync(gz);
const br = zlib.brotliCompressSync(raw);
const unbr = zlib.brotliDecompressSync(br);
console.log("zlib:", ungz.equals(raw), unbr.equals(raw), gz.length < raw.length, br.length < raw.length);

// 7. node:fs on both TMP (0-VMEXIT guest tmpfs in KVM) and DATA (host --dir mount)
if (RUN_FS) {{
  fs.mkdirSync(TMP + "/sub", {{ recursive: true }});
  fs.writeFileSync(TMP + "/sub/a.txt", "tmp-payload-123");
  const tmpRead = fs.readFileSync(TMP + "/sub/a.txt", "utf8");
  const tmpStat = fs.statSync(TMP + "/sub/a.txt");
  const tmpList = fs.readdirSync(TMP + "/sub").sort().join(",");
  fs.rmSync(TMP + "/sub", {{ recursive: true, force: true }});

  const seed = fs.readFileSync(DATA + "/seed.txt", "utf8");
  fs.mkdirSync(DATA + "/nested", {{ recursive: true }});
  fs.writeFileSync(DATA + "/nested/out.txt", "data-payload-456");
  const dataRead = fs.readFileSync(DATA + "/nested/out.txt", "utf8");
  const dataStat = fs.statSync(DATA + "/nested/out.txt");
  const dataList = fs.readdirSync(DATA + "/nested").sort().join(",");
  fs.rmSync(DATA + "/nested", {{ recursive: true, force: true }});
  fs.writeFileSync(DATA + "/persisted.txt", "from-kvm-node-fs");
  console.log("fs:", tmpRead, tmpStat.size, tmpStat.isFile(), tmpList, "|", seed, dataRead, dataStat.size, dataStat.isFile(), dataList);
}}
"#
            )
        };

        // Part A: Single-file `--node-compat` script booted on cached `--node-compat` L0 CoW snapshot!
        let l0_node_path = tmp.join("l0_node_script.js");
        fs::write(
            &l0_node_path,
            r#"
const t0 = process.hrtime.bigint();
const b = Buffer.from("l0-node:" + process.env.FOO + ":" + process.argv.slice(2).join(","), "utf8");
const t1 = process.hrtime.bigint();
console.log(b.toString("utf8"), process.cwd(), t1 >= t0);
"#,
        )
        .unwrap();
        let l0_node_res = run_vm(&VmRunOptions {
            input: l0_node_path,
            node_compat: true,
            env: vec![("FOO".into(), "bar".into())],
            args: vec!["arg1".into(), "arg2".into()],
            vm_stats: true,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run single-file --node-compat on L0");
        eprintln!(
            "vm run --node-compat L0 script: setup={} us, kvm_run={} us, dirty={} KiB, exits={}, out={:?}",
            l0_node_res.setup_us, l0_node_res.kvm_run_us, l0_node_res.dirty_kib, l0_node_res.exits, l0_node_res.stdout
        );
        assert_eq!(l0_node_res.kind, "l0-node-compat");
        assert_eq!(l0_node_res.stdout, "l0-node:bar:arg1,arg2 / true\n");

        // Part B: Full ES module `--node-compat` app (Buffer, process, node:path, node:events, node:crypto, node:zlib, node:fs)
        let vm_app_path = tmp.join("node_app_vm.js");
        fs::write(&vm_app_path, make_app("/data", "/tmp", true)).unwrap();

        let vm_res = run_vm(&VmRunOptions {
            input: vm_app_path,
            node_compat: true,
            dir_mounts: vec![("/data".into(), host_data.clone())],
            env: vec![("FOO".into(), "bar".into())],
            args: vec!["arg1".into(), "arg2".into()],
            vm_stats: true,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run --node-compat app");
        eprintln!(
            "vm run --node-compat ESM app: setup={} us, kvm_run={} us, dirty={} KiB, exits={}\n{}",
            vm_res.setup_us, vm_res.kvm_run_us, vm_res.dirty_kib, vm_res.exits, vm_res.stdout
        );
        assert_eq!(vm_res.kind, "node-compat-esm");
        assert_eq!(
            fs::read_to_string(host_data.join("persisted.txt")).unwrap(),
            "from-kvm-node-fs"
        );

        // Run the equivalent script on host Offscript with --node-compat and assert exact stdout parity!
        // (Host `run_program` denies `node:fs` by default, so we compare the Buffer/process/path/events/crypto/zlib
        // output lines directly against host and verify the KVM `fs:` output line + persisted file above.)
        let host_app_path = tmp.join("node_app_host.js");
        fs::write(
            &host_app_path,
            make_app(
                &host_ref_data.to_string_lossy(),
                &host_ref_tmp.to_string_lossy(),
                false,
            ),
        )
        .unwrap();
        let host_js_opts = crate::JavascriptOptions {
            node_compat: true,
            ..Default::default()
        };
        let (graph, _) = crate::modules::bundle_native_with_options(
            &host_app_path,
            crate::modules::Language::JavaScript,
            true,
        )
        .unwrap()
        .expect("bundle host node_compat app");
        let host_wasm = on_large_stack(move || {
            crate::module_bundle::compile_graph(graph, host_js_opts)
        })
        .expect("compile host node_compat app");
        // Set FOO=bar for host parity comparison.
        let prev_foo = std::env::var_os("FOO");
        unsafe {
            std::env::set_var("FOO", "bar");
        }
        let host_out = crate::run_program(
            &host_wasm.wasm,
            crate::RunOptions {
                argv: Some(vec![
                    "offscript".into(),
                    host_app_path.to_string_lossy().into_owned(),
                    "arg1".into(),
                    "arg2".into(),
                ]),
                ..Default::default()
            },
        )
        .expect("run host node_compat app");
        match prev_foo {
            Some(v) => unsafe { std::env::set_var("FOO", v) },
            None => unsafe { std::env::remove_var("FOO") },
        }

        let vm_lines: Vec<&str> = vm_res.stdout.lines().collect();
        let host_lines: Vec<&str> = host_out.lines().collect();
        assert_eq!(vm_lines.len(), 7);
        assert_eq!(host_lines.len(), 6);
        assert_eq!(
            &vm_lines[..6],
            &host_lines[..],
            "KVM --node-compat output must exactly match host offscript --node-compat!"
        );
        assert_eq!(
            vm_lines[6],
            "fs: tmp-payload-123 15 true a.txt | hello-from-seed data-payload-456 16 true out.txt"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn vm_run_shared_array_buffer_and_atomics_parity_with_host() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("sab_tests");
        fs::create_dir_all(&tmp).unwrap();

        let src = r#"
const sab = new SharedArrayBuffer(64);
const i32 = new Int32Array(sab);
Atomics.store(i32, 0, 10);
const prevAdd = Atomics.add(i32, 0, 5);
const prevSub = Atomics.sub(i32, 0, 3);
const prevOr = Atomics.or(i32, 0, 0x10);
const prevAnd = Atomics.and(i32, 0, 0x1f);
const prevXor = Atomics.xor(i32, 0, 0x05);
const prevEx = Atomics.exchange(i32, 1, 99);
const casHit = Atomics.compareExchange(i32, 1, 99, 123);
const casMiss = Atomics.compareExchange(i32, 1, 99, 456);
const slice = new Int32Array(sab.slice(0, 8));
console.log(
  "sab:",
  sab.byteLength,
  prevAdd, prevSub, prevOr, prevAnd, prevXor,
  Atomics.load(i32, 0),
  prevEx, casHit, casMiss,
  Atomics.load(i32, 1),
  slice[0], slice[1]
);
"#;
        let sab_path = tmp.join("sab.js");
        fs::write(&sab_path, src).unwrap();

        let vm_res = run_vm(&VmRunOptions {
            input: sab_path,
            cache_dir: Some(cache.dir.clone()),
            ..Default::default()
        })
        .expect("vm run SharedArrayBuffer + Atomics");
        eprintln!(
            "vm run SharedArrayBuffer + Atomics: kvm_run={} us, dirty={} KiB, exits={}, out={:?}",
            vm_res.kvm_run_us, vm_res.dirty_kib, vm_res.exits, vm_res.stdout
        );
        assert_eq!(vm_res.exits, 1, "SharedArrayBuffer + Atomics MUST take 0 host VMEXITs");

        let host_art = on_large_stack(|| {
            crate::compile_javascript_with_options(src, crate::JavascriptOptions::default())
        })
        .expect("compile host SAB test");
        let host_out = crate::run_program(&host_art.wasm, crate::RunOptions::default())
            .expect("run host SAB test");
        assert_eq!(vm_res.stdout, host_out);
        assert_eq!(
            vm_res.stdout,
            "sab: 64 10 15 12 28 28 25 0 99 123 123 25 123\n"
        );
    }

    /// One loaded `L0` cache for the test process: restored VMs keep raw
    /// pointers into its Slot 0 kernel image, so it must outlive them.
    fn shared_l0() -> &'static LoadedL0Cache {
        static L0: OnceLock<LoadedL0Cache> = OnceLock::new();
        L0.get_or_init(|| {
            let opts = PrewarmOptions { cache_dir: Some(shared_test_cache().dir.clone()), unikernel_elf: None };
            load_or_prewarm(&opts, Some(&current_script_runtime_id().unwrap())).unwrap()
        })
    }

    /// Compile `js` as a request-loop app and capture its `[L0 + L1]` template.
    fn request_loop_template(
        cache: &TestCacheFixture,
        name: &str,
        js: &str,
        http: bool,
    ) -> (Vec<u8>, Arc<MaterializedSnapshot>, usize, HandlerKind) {
        let tmp = cache.dir.join("bridge_bench");
        fs::create_dir_all(&tmp).unwrap();
        let path = tmp.join(format!("{}.js", name.replace('+', "_")));
        fs::write(&path, js).unwrap();
        let mut prepared = load_and_prepare_js_source(&path, false, http).unwrap();
        if name.ends_with("+no-warmup") {
            // A/B only: drop the `$init` Fetch/URL warm-up block from the epilogue.
            let start = prepared.js_source.find("  // Initialize Fetch/URL/Headers state").unwrap();
            let end = prepared.js_source[start..].find("  } catch (e) {}\n").unwrap() + start + 17;
            prepared.js_source.replace_range(start..end, "");
        }
        let (unit, _, _) = compile_unit_to_cwasm(&prepared).unwrap();
        let l0 = shared_l0();
        let kvm = Kvm::new().unwrap();
        let mut vm = WarmVm::restore_from_layers(&kvm, &l0.kernel, &l0.l0_template, &[], Some(&unit), fresh_rng_seed(), 1).unwrap();
        let (l1, _) = vm.run_to_l1_checkpoint(&default_offscript_run_request(), l0.l0_sha256, true).unwrap();
        drop(vm);
        let pages = l1.pages.len();
        let tmpl = Arc::new(MaterializedSnapshot::from_layers(&l0.l0_layer, &[&l1]).unwrap());
        (unit, tmpl, pages, prepared.handler_kind)
    }

    fn fresh_request_vm(unit: &[u8], tmpl: &MaterializedSnapshot) -> WarmVm {
        let kvm = Kvm::new().unwrap();
        WarmVm::restore_from_layers(&kvm, &shared_l0().kernel, tmpl, &[], Some(unit), fresh_rng_seed(), 2).unwrap()
    }

    fn pct(sorted: &[u64], p: usize) -> u64 {
        sorted[((sorted.len() - 1) * p) / 100]
    }

    /// Frame `reqs` as one batch (`M`) ingress.
    #[cfg(feature = "http")]
    fn batch_ingress(reqs: &[&[u8]]) -> Vec<u8> {
        let mut ing = b"M".to_vec();
        for r in reqs {
            ing.extend_from_slice(format!("{:07}", r.len()).as_bytes());
            ing.extend_from_slice(r);
        }
        ing
    }

    /// Batch turns (`M` ingress) give every request the reply its own turn
    /// gives, in order: settled replies come back together, and the request
    /// that stops a batch (pending timer, byte stream) finishes in a `C` turn.
    #[cfg(feature = "http")]
    #[test]
    fn vm_http_batch_turns_match_single_turns() {
        let cache = shared_test_cache();
        let app = r##"
let n = 0;
serve(async (req) => {
  n++;
  const u = new URL(req.url), p = u.pathname, i = u.searchParams.get("i");
  if (p === "/timer") { await new Promise((r) => setTimeout(r, 5)); return Response.json({ timer: i, n }); }
  if (p === "/stream") {
    const enc = new TextEncoder();
    let k = 0;
    return new Response(new ReadableStream({
      async pull(c) {
        await new Promise((r) => setTimeout(r, 2));
        if (++k > 3) c.close(); else c.enqueue(enc.encode("chunk" + k + "#" + i + ";"));
      }
    }), { headers: { "content-type": "application/octet-stream" } });
  }
  if (p === "/unicode") return new Response("h\u00e9llo \ud83d\ude00 " + i + " " + n);
  if (p === "/lone") return new Response("x\ud83d");
  if (p === "/big") return new Response("b".repeat(6000) + i);
  if (p === "/throw") throw new Error("boom " + i);
  if (p === "/empty") return new Response(null, { status: 204, headers: { "x-e": i } });
  if (p === "/post") return new Response(req.method + ":" + (await req.text()) + ":" + n, { status: 201 });
  return new Response("sync " + i + " " + n, { headers: { "x-n": String(n) } });
});
"##;
        let (unit, tmpl, _, kind) = request_loop_template(cache, "batch_turns", app, true);
        assert_eq!(kind, HandlerKind::Http);
        let paths = [
            "/sync", "/timer", "/sync", "/stream", "/unicode", "/lone", "/big", "/throw", "/empty", "/post",
            "/timer", "/sync", "/stream",
        ];
        let reqs: Vec<Vec<u8>> = paths
            .iter()
            .enumerate()
            .map(|(i, p)| {
                if *p == "/post" {
                    format!("LPOST\thttp://127.0.0.1:8080{p}?i={i}\ncontent-type\ttext/plain\n\nbody {i}").into_bytes()
                } else {
                    format!("LGET\thttp://127.0.0.1:8080{p}?i={i}\nhost\t127.0.0.1:8080\n\n").into_bytes()
                }
            })
            .collect();
        let reqs: Vec<&[u8]> = reqs.iter().map(|r| r.as_slice()).collect();

        let mut single_vm = fresh_request_vm(&unit, &tmpl);
        let single: Vec<String> = reqs.iter().map(|r| single_vm.serve_request(r).unwrap().response).collect();
        single_vm.shutdown().unwrap();

        let mut vm = fresh_request_vm(&unit, &tmpl);
        assert_eq!(vm.serve_request(b"M").unwrap().response, "200\nx-offscript-batch\t0;\n\n");
        assert!(vm.serve_request(b"C").unwrap().response.contains("no request in flight"));
        let (mut batched, mut turns, mut resumed) = (Vec::new(), 0, 0);
        let mut next = 0;
        while next < reqs.len() {
            let envelope = vm.serve_request(&batch_ingress(&reqs[next..])).unwrap().response;
            turns += 1;
            let (head, body) = envelope.split_once("\n\n").expect("batch reply head");
            let header = head.strip_prefix("200\n").expect("batch reply status");
            let (done, in_flight, lens) = serve::parse_batch_header(header.as_bytes()).expect("batch header");
            let reply = serve::BatchReply {
                header: bytes::Bytes::copy_from_slice(header.as_bytes()),
                body: bytes::Bytes::copy_from_slice(body.as_bytes()),
            };
            let mut parts = Vec::new();
            serve::split_batch_reply(&reply, lens, done, &mut parts).expect("batch reply body");
            batched.extend(parts.iter().map(|b| String::from_utf8(b.to_vec()).unwrap()));
            next += done;
            if in_flight {
                batched.push(vm.serve_request(b"C").unwrap().response);
                resumed += 1;
                next += 1;
            }
        }
        vm.shutdown().unwrap();
        eprintln!("{} requests: {turns} batch turns, {resumed} resumed in-flight requests", reqs.len());
        // [0 | timer 1], [2 | stream 3], [4..=9 | timer 10], [11 | stream 12].
        assert_eq!(resumed, 4, "both timers and both streams stop a batch");
        assert_eq!(turns, 4);
        assert_eq!(batched.len(), single.len());
        for (i, (b, s)) in batched.iter().zip(&single).enumerate() {
            assert_eq!(b, s, "request {i} ({}) differs between batch and single turns", paths[i]);
        }
        assert!(single[1].contains("\"timer\":\"1\""), "{}", single[1]);
        assert!(single[3].ends_with("chunk1#3;chunk2#3;chunk3#3;"), "{}", single[3]);
        assert!(single[4].ends_with("h\u{e9}llo \u{1f600} 4 5"), "{}", single[4]);
        assert!(single[5].ends_with("x\u{fffd}"), "{}", single[5]);
        assert!(single[7].starts_with("500\n"), "{}", single[7]);
        assert!(single[9].ends_with("POST:body 9:10"), "{}", single[9]);
    }

    /// Script fallback timers keep their scheduling turn across awaits. Errors
    /// from a completed request must still dispatch, without failing a later one.
    #[test]
    fn vm_script_timer_exceptions_belong_to_the_scheduling_request() {
        let app = r#"
let seen = [];
addEventListener("error", e => { seen.push(e.error.message); e.preventDefault(); });
serve(async req => {
  if (req.url.endsWith("/old")) {
    setTimeout(() => { throw new Error("old"); }, 2);
    return new Response("scheduled");
  }
  if (req.url.endsWith("/wait")) {
    await new Promise(resolve => setTimeout(resolve, 12));
    return new Response(seen.join(","));
  }
  if (req.url.endsWith("/recover")) {
    setTimeout(() => { throw new Error("early"); }, 1);
    return new Promise(resolve => setTimeout(() => resolve(new Response("later")), 12));
  }
  if (req.url.endsWith("/reject")) {
    return new Promise((resolve, reject) => setTimeout(() => reject(new Error("rejected")), 1));
  }
  await Promise.resolve();
  return new Promise(() => {
    const id = setTimeout(() => { clearTimeout(id); throw new Error("current"); }, 2);
  });
});
"#;
        let (unit, tmpl, _, kind) = request_loop_template(shared_test_cache(), "script_timer_error", app, true);
        assert_eq!(kind, HandlerKind::Http);
        let mut vm = fresh_request_vm(&unit, &tmpl);
        for (path, status, body) in [
            ("old", "200", "scheduled"),
            ("wait", "200", "old"),
            ("throw", "500", "current"),
            ("reject", "500", "rejected"),
            ("recover", "200", "later"),
            ("wait", "200", "old,current,early"),
        ] {
            let req = format!("LGET\thttp://localhost/{path}\n\n");
            let reply = vm.serve_request(req.as_bytes()).unwrap().response;
            let (head, text) = reply.split_once("\n\n").expect("HTTP response");
            assert_eq!(head.lines().next(), Some(status), "{path}: {reply}");
            if status == "500" {
                assert!(text.contains(body), "{path}: {reply}");
            } else {
                assert_eq!(text, body, "{path}: {reply}");
            }
        }
        vm.shutdown().unwrap();
    }

    /// `vm serve` on a stateful HTTP worker: requests of concurrent
    /// keep-alive connections that are ready together share VM turns
    /// (`stats.batches`), with timer and stream handlers mixed in, and every
    /// connection gets its own reply.
    #[cfg(feature = "http")]
    #[test]
    fn vm_serve_batches_concurrent_keep_alive_requests() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("serve_batching");
        fs::create_dir_all(&tmp).unwrap();
        let app = tmp.join("batch_app.js");
        fs::write(
            &app,
            r##"
let hits = 0;
serve(async (req) => {
  hits++;
  const u = new URL(req.url), p = u.pathname, i = u.searchParams.get("i");
  if (p === "/block") { const end = Date.now() + 40; while (Date.now() < end) {} return new Response("blocked"); }
  if (p === "/timer") { await new Promise((r) => setTimeout(r, 3)); return Response.json({ timer: i }); }
  if (p === "/mixed") {
    const left = "a".repeat(65536) + "\ud83d";
    const right = "\udc2c" + i;
    return new Response(left + right, { headers: { "content-type": "text/plain; charset=UTF-8" } });
  }
  if (p === "/stream") {
    const enc = new TextEncoder();
    let k = 0;
    return new Response(new ReadableStream({
      async pull(c) {
        await new Promise((r) => setTimeout(r, 1));
        if (++k > 3) c.close(); else c.enqueue(enc.encode("s" + k + "#" + i + ";"));
      }
    }), { headers: { "content-type": "application/octet-stream" } });
  }
  return new Response("sync " + i + " \u00e9", { headers: { "x-i": i } });
});
"##,
        )
        .unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: app.clone(),
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                cache_dir: Some(cache.dir.clone()),
                ..Default::default()
            })
            .await
            .unwrap();
            let base = format!("http://{}", srv.address);
            // One keep-alive connection per client.
            let clients: Vec<reqwest::Client> =
                (0..12).map(|_| reqwest::Client::builder().pool_max_idle_per_host(1).build().unwrap()).collect();
            let blocker = reqwest::Client::new();
            for (k, c) in clients.iter().enumerate() {
                let r = c.get(format!("{base}/sync?i={k}")).send().await.unwrap();
                assert_eq!(r.text().await.unwrap(), format!("sync {k} \u{e9}"));
            }
            let before = srv.stats();
            let rounds = 4;
            for round in 0..rounds {
                // Hold the VM so every client's next request is ready at once.
                let (b, url) = (blocker.clone(), format!("{base}/block"));
                let block = tokio::spawn(async move { b.get(url).send().await.unwrap().text().await.unwrap() });
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                let mut tasks = Vec::new();
                for (k, c) in clients.iter().enumerate() {
                    let path = match k % 6 {
                        1 => "/timer",
                        3 => "/stream",
                        5 => "/mixed",
                        _ => "/sync",
                    };
                    let (c, url) = (c.clone(), format!("{base}{path}?i={k}"));
                    tasks.push(tokio::spawn(async move {
                        let r = c.get(url).send().await.unwrap();
                        let status = r.status().as_u16();
                        let x_i = r.headers().get("x-i").map(|v| v.to_str().unwrap().to_owned());
                        (k, path, status, x_i, r.text().await.unwrap())
                    }));
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                }
                for task in tasks {
                    let (k, path, status, x_i, body) = task.await.unwrap();
                    assert_eq!(status, 200, "round {round} {path} #{k}: {body}");
                    match path {
                        "/timer" => assert_eq!(body, format!("{{\"timer\":\"{k}\"}}")),
                        "/mixed" => assert_eq!(body, format!("{}🐬{k}", "a".repeat(65536))),
                        "/stream" => assert_eq!(body, format!("s1#{k};s2#{k};s3#{k};")),
                        _ => {
                            assert_eq!(body, format!("sync {k} \u{e9}"), "round {round}");
                            assert_eq!(x_i.as_deref(), Some(k.to_string().as_str()));
                        }
                    }
                }
                assert_eq!(block.await.unwrap(), "blocked");
            }
            let stats = srv.shutdown().await.unwrap();
            eprintln!(
                "vm serve batching: {} requests, {} batch turns answered {} requests, {} exits (from {} before the rounds)",
                stats.requests, stats.batches, stats.batched_requests, stats.total_exits, before.total_exits,
            );
            assert_eq!(stats.errors, 0);
            assert_eq!(stats.requests, 12 + rounds * 13);
            assert!(stats.batches >= rounds, "{stats:?}");
            assert!(stats.batched_requests >= 2 * stats.batches, "{stats:?}");
        });
    }

    #[test]
    fn vm_http_lazy_request_bridge_matches_eager_request_semantics() {
        let cache = shared_test_cache();
        let handler = r#"
let n = 0;
serve((req) => {
  n++;
  const p = new URL(req.url).pathname;
  if (p === "/info") {
    return Response.json({
      m: req.method, url: req.url, inst: req instanceof Request,
      tag: Object.prototype.toString.call(req), keys: Object.keys(req).length,
      json: JSON.stringify(req), a: req.headers.get("x-a"), host: req.headers.get("host"),
      same: req.headers === req.headers, cache: req.cache, mode: req.mode, used: req.bodyUsed, n
    }, { headers: { "x-n": String(n) } });
  }
  if (p === "/echo") {
    return req.text().then((body) => new Response(
      req.method + ":" + body + ":" + req.headers.get("content-type") + ":" + req.bodyUsed,
      { status: 201, headers: [["x-a", "1"], ["x-a", "2"]] }));
  }
  if (p === "/wait") return (async () => { await null; await null; return new Response("waited " + n); })();
  if (p === "/throw") throw new Error("boom");
  if (p === "/reject") return Promise.reject(new Error("nope"));
  if (p === "/empty") return new Response(null, { status: 204, headers: { "x-e": "1" } });
  if (p === "/stream") {
    return new Response(new ReadableStream({ start(c) { c.enqueue(new TextEncoder().encode("chunk")); c.close(); } }));
  }
  if (p === "/clone") { const c = req.clone(); return new Response(c.url + "|" + c.method + "|" + c.headers.get("x-a")); }
  if (p === "/text") return "plain " + req.method;
  if (p === "/micro") {
    Promise.resolve().then(() => { n += 100; });
    return new Response("micro " + n);
  }
  return new Response("nf", { status: 404 });
});
"#;
        // Naming `fetch` disables lazy requests (the eager, real-`Request` reference).
        let eager_src = format!("const __uses_fetch = typeof fetch;\n{handler}");
        let ingress: Vec<&[u8]> = vec![
            b"LGET\thttp://127.0.0.1:8080/info?q=1\nhost\t127.0.0.1:8080\nx-a\t  spaced  \n\n",
            b"LPOST\thttp://127.0.0.1:8080/echo\ncontent-type\ttext/plain\nx-a\tv\n\nhello\n\nworld",
            b"LGET\thttp://127.0.0.1:8080/wait\n\n",
            b"LGET\thttp://127.0.0.1:8080/throw\n\n",
            b"LGET\thttp://127.0.0.1:8080/reject\n\n",
            b"LGET\thttp://127.0.0.1:8080/empty\n\n",
            b"LGET\thttp://127.0.0.1:8080/stream\n\n",
            b"LGET\thttp://127.0.0.1:8080/clone\nx-a\tc\n\n",
            b"LGET\thttp://127.0.0.1:8080/text\n\n",
            b"LGET\thttp://127.0.0.1:8080/micro\n\n",
            b"LGET\thttp://127.0.0.1:8080/info\n\n",
            b"EGET\thttp://LOCALHOST:80/a/../info\n\n",
            b"{\"m\":\"POST\",\"u\":\"http://127.0.0.1/echo\",\"h\":[[\"content-type\",\"a/b\"]]}\nlegacy",
        ];
        let run = |name: &str, src: &str, spsc: bool| -> Vec<String> {
            let (unit, tmpl, _, kind) = request_loop_template(cache, name, src, true);
            assert_eq!(kind, HandlerKind::Http);
            let mut vm = fresh_request_vm(&unit, &tmpl);
            let out = if spsc {
                let ing = ingress.clone();
                let (out, stats) = vm
                    .serve_spsc(
                        SpscConfig::default(),
                        move |ring| ing.iter().map(|i| ring.call(i).unwrap().response).collect::<Vec<_>>(),
                        |vm| vm.reset_to_template(&tmpl, fresh_rng_seed()).map(|_| ()),
                    )
                    .unwrap();
                assert_eq!(stats.faults, 0);
                out
            } else {
                ingress.iter().map(|i| vm.serve_request(i).unwrap().response).collect()
            };
            vm.shutdown().unwrap();
            out
        };
        let lazy = run("bridge_lazy", handler, false);
        let eager = run("bridge_eager", &eager_src, false);
        let lazy_ring = run("bridge_lazy", handler, true);
        // Error stacks carry source positions, which differ between the two sources.
        let strip = |r: &String| if r.starts_with("500\n") { r.lines().take(4).collect::<Vec<_>>().join("\n") } else { r.clone() };
        for (i, ((l, e), s)) in lazy.iter().zip(&eager).zip(&lazy_ring).enumerate() {
            eprintln!("bridge[{i}] lazy={l:?}");
            assert_eq!(strip(l), strip(e), "lazy vs eager request {i}");
            assert_eq!(l, s, "classic vs SPSC request {i}");
        }
        assert!(lazy[0].starts_with("200\ncontent-type\tapplication/json\nx-n\t1\n\n{"));
        for frag in ["\"inst\":true", "\"tag\":\"[object Request]\"", "\"keys\":0", "\"json\":\"{}\"",
                     "\"a\":\"spaced\"", "\"same\":true", "\"cache\":\"default\"", "\"used\":false",
                     "\"url\":\"http://127.0.0.1:8080/info?q=1\""] {
            assert!(lazy[0].contains(frag), "missing {frag} in {}", lazy[0]);
        }
        assert_eq!(lazy[1], "201\ncontent-type\ttext/plain;charset=UTF-8\nx-a\t1, 2\n\nPOST:hello\n\nworld:text/plain:true");
        assert_eq!(lazy[2], "200\ncontent-type\ttext/plain;charset=UTF-8\n\nwaited 3");
        assert!(lazy[3].starts_with("500\ncontent-type\ttext/plain;charset=UTF-8\n\n") && lazy[3].contains("boom"));
        assert!(lazy[4].starts_with("500\n") && lazy[4].contains("nope"));
        assert_eq!(lazy[5], "204\nx-e\t1\n\n");
        assert_eq!(lazy[6], "200\n\nchunk");
        assert_eq!(lazy[7], "200\ncontent-type\ttext/plain;charset=UTF-8\n\nhttp://127.0.0.1:8080/clone|GET|c");
        assert_eq!(lazy[8], "200\ncontent-type\ttext/plain;charset=UTF-8\n\nplain GET");
        assert_eq!(lazy[9], "200\ncontent-type\ttext/plain;charset=UTF-8\n\nmicro 10");
        // The /micro job ran in that request's checkpoint (n: 11 -> 111).
        assert!(lazy[10].contains("\"n\":111"), "{}", lazy[10]);
        assert!(lazy[11].contains("\"url\":\"http://localhost/info\""), "{}", lazy[11]);
        assert_eq!(lazy[12], "201\ncontent-type\ttext/plain;charset=UTF-8\nx-a\t1, 2\n\nPOST:legacy:a/b:true");
    }

    /// The body of a request-loop response (`STATUS\nheaders\n\nbody`).
    fn response_body(response: &str) -> &str {
        response.split_once("\n\n").map_or(response, |(_, body)| body)
    }

    /// `Math.random`, Web `crypto.getRandomValues` and `crypto.randomUUID`
    /// never repeat across `reset_to_template` or across VMs restored from
    /// one `L1`, although `$init` drew from each API before the snapshot.
    /// Shells are restored at the template's own generation, which used to
    /// skip the guest's reseed (`NodeL0::spawn_shell`); one seed always gives
    /// the same values (a single seeding point).
    #[test]
    fn vm_random_values_differ_across_resets_and_restores() {
        let cache = shared_test_cache();
        let src = r#"
const bytes = () => Array.from(crypto.getRandomValues(new Uint8Array(16))).join(".");
const early = [Math.random(), crypto.randomUUID(), bytes()].join(" ");
serve(() => new Response([early, Math.random(), crypto.randomUUID(), bytes()].join("\n")));
"#;
        let (unit, tmpl, _, kind) = request_loop_template(cache, "random_values", src, true);
        assert_eq!(kind, HandlerKind::Http);
        let get: &[u8] = b"LGET\thttp://127.0.0.1:8080/\n\n";
        let kvm = Kvm::new().unwrap();
        let shell = |seed| {
            WarmVm::restore_from_layers(&kvm, &shared_l0().kernel, &tmpl, &[], Some(&unit), seed, 1).unwrap()
        };
        let draw = |vm: &mut WarmVm| -> Vec<String> {
            let response = vm.serve_request(get).unwrap().response;
            assert!(response.starts_with("200\n"), "{response}");
            response_body(&response).lines().map(str::to_owned).collect()
        };

        let mut a = shell(fresh_rng_seed());
        let a1 = draw(&mut a);
        a.reset_to_template(&tmpl, fresh_rng_seed()).unwrap();
        let a2 = draw(&mut a);
        a.reset_to_template(&tmpl, fresh_rng_seed()).unwrap();
        let a3 = draw(&mut a);
        let mut b = shell(fresh_rng_seed());
        let b1 = draw(&mut b);
        eprintln!("random values: a1={a1:?} a2={a2:?} b1={b1:?}");
        let turns = [&a1, &a2, &a3, &b1];
        for t in turns {
            assert_eq!(t.len(), 4, "{t:?}");
            // `$init`'s values are part of the snapshot, the same everywhere.
            assert_eq!(t[0], a1[0]);
            assert!(!t[1..].contains(&t[0]));
        }
        for (api, i) in [("Math.random", 1), ("crypto.randomUUID", 2), ("crypto.getRandomValues", 3)] {
            let mut seen: Vec<&str> = turns.iter().map(|t| t[i].as_str()).collect();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), turns.len(), "{api} repeated across resets / restores: {turns:?}");
        }

        // Two shells given the same seed draw the same values.
        let seed = fresh_rng_seed();
        let (mut c, mut d) = (shell(seed), shell(seed));
        let (c1, d1) = (draw(&mut c), draw(&mut d));
        assert_eq!(c1, d1);
        assert_ne!(c1[1..], a1[1..]);
        for mut vm in [a, b, c, d] {
            vm.shutdown().unwrap();
        }
    }

    /// Per-call cost of the random APIs inside the guest, in ns
    /// (`cargo test ... -- --ignored --nocapture random_api_per_call`).
    #[test]
    #[ignore]
    fn vm_random_api_per_call_cost_benchmark() {
        let cache = shared_test_cache();
        let src = r#"
const now = () => Date.now();
const per = (n, f) => { const s = now(); f(n); return ((now() - s) * 1e6 / n).toFixed(1); };
serve(() => {
  let sink = 0;
  const small = new Uint8Array(16), big = new Uint8Array(65536);
  const out = {
    math: per(4000000, (n) => { for (let i = 0; i < n; i++) sink += Math.random(); }),
    uuid: per(400000, (n) => { for (let i = 0; i < n; i++) sink += crypto.randomUUID().length; }),
    grv16: per(400000, (n) => { for (let i = 0; i < n; i++) sink += crypto.getRandomValues(small)[0]; }),
    grv64k: per(2000, (n) => { for (let i = 0; i < n; i++) sink += crypto.getRandomValues(big)[0]; }),
  };
  out.sink = sink > 0;
  return new Response(JSON.stringify(out));
});
"#;
        let (unit, tmpl, _, _) = request_loop_template(cache, "random_bench", src, true);
        let kvm = Kvm::new().unwrap();
        let mut vm =
            WarmVm::restore_from_layers(&kvm, &shared_l0().kernel, &tmpl, &[], Some(&unit), fresh_rng_seed(), 1).unwrap();
        for round in 0..5 {
            let response = vm.serve_request(b"LGET\thttp://127.0.0.1:8080/\n\n").unwrap().response;
            eprintln!("random API ns/call round {round}: {}", response_body(&response));
            vm.reset_to_template(&tmpl, fresh_rng_seed()).unwrap();
        }
        vm.shutdown().unwrap();
    }

    // The adaptive guest waits as little as 25 µs. If both peers share one
    // run queue, a scheduler timeslice can therefore cost one exit per post.
    // Only pin this two-thread benchmark, inside the caller's original mask.
    struct SpscAffinity(Vec<usize>);

    impl Drop for SpscAffinity {
        fn drop(&mut self) {
            affinity::set_current_thread_cpus(&self.0);
        }
    }

    fn separate_spsc_peers() -> Option<(SpscAffinity, usize)> {
        let cpus = affinity::allowed_cpus();
        let current = unsafe { libc::sched_getcpu() } as usize;
        let runner = cpus.iter().copied().find(|&cpu| cpu == current).or_else(|| cpus.first().copied())?;
        let siblings = |cpu| fs::read_to_string(format!("/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list")).ok();
        let core = siblings(runner);
        let producer = cpus.iter().copied().filter(|&cpu| cpu != runner)
            .max_by_key(|&cpu| siblings(cpu) != core)?;
        affinity::pin_current_thread(runner);
        eprintln!("SPSC runner CPU {runner}, producer CPU {producer}");
        Some((SpscAffinity(cpus), producer))
    }

    /// WarmVm-level A/B of one request turn: classic 1-`VMEXIT` `serve_request`,
    /// `--stateless-reset` (delta reset + request), and the adaptive SPSC ring.
    #[test]
    fn vm_http_bridge_and_spsc_ring_benchmark() {
        let cache = shared_test_cache();
        let lazy_get: &str = "LGET\thttp://127.0.0.1:41234/lookup?k=item-7\nhost\t127.0.0.1:41234\naccept\t*/*\n\n";
        let legacy_get: &str = "{\"m\":\"GET\",\"u\":\"http://127.0.0.1:41234/lookup?k=item-7\",\"h\":[[\"host\",\"127.0.0.1:41234\"],[\"accept\",\"*/*\"]]}\n";
        let variants: Vec<(&str, &str, bool, &str)> = vec![
            ("raw-lookup", "const tbl = new Map(); for (let i = 0; i < 128; i++) tbl.set(\"/k/\" + i, \"val-\" + (i * i));\n__es.module_host = (_op, path) => tbl.get(path) || \"miss\";", false, "/k/12"),
            ("serve-json-method", "serve((req) => Response.json({ ok: true, m: req.method }));", true, lazy_get),
            ("serve-json-method-legacy-in", "serve((req) => Response.json({ ok: true, m: req.method }));", true, legacy_get),
            ("serve-json-url", "serve((req) => Response.json({ ok: true, path: new URL(req.url).pathname }));", true, lazy_get),
            ("serve-json-url+no-warmup", "serve((req) => Response.json({ ok: true, path: new URL(req.url).pathname }));", true, lazy_get),
            ("serve-async-text", "serve(async (req) => { const u = new URL(req.url); return new Response(\"k=\" + u.searchParams.get(\"k\"), { status: 200, headers: { \"x-vm\": \"offscript-kvm\" } }); });", true, lazy_get),
        ];
        for (name, js, http, ingress) in variants {
            let (unit, tmpl, l1_pages, _) = request_loop_template(cache, name, js, http);
            let ingress = ingress.as_bytes();

            // Classic: 1 KVM_RUN per request; the dirty log is fetched only
            // at the next reset (`dirty` = union over all 300 turns).
            let mut vm = fresh_request_vm(&unit, &tmpl);
            let first = vm.serve_request_measuring_dirty(ingress).unwrap();
            let (first_us, first_dirty) = (first.kvm_run_micros, first.dirty_slot3_pages);
            let expected = first.response.clone();
            let mut lats = Vec::new();
            let mut exits = 0u64;
            for _ in 0..300 {
                let rep = vm.serve_request(ingress).unwrap();
                assert_eq!(rep.dirty_slot3_pages, 0);
                lats.push(rep.kvm_run_micros);
                exits += u64::from(rep.exits);
            }
            lats.sort_unstable();
            let dirty = vm.drain_dirty_slot3_pages().unwrap();

            // A/B: the previous classic protocol, which fetched the dirty log
            // (re-write-protecting Slot 3) after every request.
            let mut elats = Vec::new();
            let mut edirty = 0usize;
            for _ in 0..300 {
                let rep = vm.serve_request_measuring_dirty(ingress).unwrap();
                elats.push(rep.kvm_run_micros);
                edirty = rep.dirty_slot3_pages;
            }
            elats.sort_unstable();

            // Stateless: delta reset to L1 + 1 request.
            let mut slats = Vec::new();
            let mut resets = Vec::new();
            let mut sdirty = 0usize;
            for _ in 0..100 {
                let t = Instant::now();
                vm.reset_to_template(&tmpl, fresh_rng_seed()).unwrap();
                resets.push(t.elapsed().as_micros() as u64);
                // The reset fetches the dirty log anyway; draining here
                // instead costs nothing extra and reports the page count.
                let rep = vm.serve_request_measuring_dirty(ingress).unwrap();
                slats.push(rep.kvm_run_micros);
                sdirty = rep.dirty_slot3_pages;
                if !http || name.starts_with("serve-json") {
                    assert_eq!(rep.response, expected, "{name} stateless response");
                }
            }
            slats.sort_unstable();
            resets.sort_unstable();
            vm.shutdown().unwrap();

            // SPSC ring: back-to-back producer on its own thread.
            let mut vm = fresh_request_vm(&unit, &tmpl);
            let n = 3000usize;
            let affinity = separate_spsc_peers();
            let producer_cpu = affinity.as_ref().map(|(_, cpu)| *cpu);
            let ((mut rlats, wall, first_resp), stats) = vm
                .serve_spsc(
                    SpscConfig::default(),
                    |ring| {
                        if let Some(cpu) = producer_cpu {
                            affinity::pin_current_thread(cpu);
                        }
                        let first = ring.call(ingress).unwrap().response;
                        let t = Instant::now();
                        let mut v = Vec::with_capacity(n);
                        for _ in 0..n {
                            let r = ring.call(ingress).unwrap();
                            v.push(r.service_micros);
                        }
                        (v, t.elapsed(), first)
                    },
                    |vm| vm.reset_to_template(&tmpl, fresh_rng_seed()).map(|_| ()),
                )
                .unwrap();
            drop(affinity);
            vm.shutdown().unwrap();
            rlats.sort_unstable();
            if !http || name.starts_with("serve-json") {
                assert_eq!(first_resp, expected, "{name} SPSC response");
            }
            let ring_ratio = stats.exits as f64 / stats.requests as f64;
            eprintln!(
                "BENCH {name:>28}: L1={l1_pages} pg | 1st req={first_us} us ({first_dirty} pg) | classic p50={} p90={} us exits/req={:.2} dirty(300 turns)={dirty} pg | \
                 classic+per-turn dirty log p50={} p90={} us dirty={edirty} pg | stateless p50={} us (+reset p50={} us) dirty={sdirty} pg | \
                 SPSC p50={} p99={} us {:.0} req/s exits={} parks={} exits/req={:.4} | resp={:?}",
                pct(&lats, 50), pct(&lats, 90), exits as f64 / 300.0,
                pct(&elats, 50), pct(&elats, 90),
                pct(&slats, 50), pct(&resets, 50),
                pct(&rlats, 50), pct(&rlats, 99), n as f64 / wall.as_secs_f64(),
                stats.exits, stats.parks, ring_ratio,
                &expected[..expected.len().min(70)],
            );
            assert_eq!(stats.requests, n as u64 + 1);
            assert_eq!(stats.faults, 0);
            assert!(ring_ratio < 0.05, "{name}: SPSC exits/request {ring_ratio}");
        }
    }

    /// `vm serve` end to end over hyper: binary bodies both ways (`B`
    /// ingress), large text, timer-driven async handlers and a live
    /// timer-paced `ReadableStream`, stateful and with stateless reset.
    #[cfg(feature = "http")]
    /// An ES module app importing a sibling module and a `node_modules`
    /// package, with `export default { fetch }`, served directly and from a
    /// `.uksnap`: the graph is linked into the `L1` template at `$init`.
    #[test]
    fn vm_serve_es_module_graph_with_node_modules() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("serve_esm_graph");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("node_modules/shout/lib")).unwrap();
        fs::write(
            tmp.join("app.mjs"),
            r#"import { greet, counter } from "./lib/greet.mjs";
import shout, { suffix } from "shout";
export const version = 2;
export default {
  async fetch(req) {
    const url = new URL(req.url);
    const name = url.searchParams.get("name") ?? "world";
    const body = req.method === "POST" ? await req.text() : "";
    return new Response(shout(greet(name)) + suffix + body, {
      headers: {
        "content-type": "text/plain",
        "x-count": String(counter()),
        "x-request": String(req instanceof Request),
        "x-url": String(import.meta.url.endsWith("/app.mjs")),
      },
    });
  },
};
"#,
        )
        .unwrap();
        fs::create_dir_all(tmp.join("lib")).unwrap();
        fs::write(
            tmp.join("lib/greet.mjs"),
            "let n = 0;\nexport function greet(name) { return `hello ${name}`; }\nexport const counter = () => ++n;\n",
        )
        .unwrap();
        fs::write(
            tmp.join("node_modules/shout/package.json"),
            r#"{"name":"shout","type":"module","exports":{".":{"import":"./lib/index.js"}}}"#,
        )
        .unwrap();
        fs::write(
            tmp.join("node_modules/shout/lib/index.js"),
            "export const suffix = \"!\";\nexport default function shout(s) { return s.toUpperCase(); }\n",
        )
        .unwrap();
        let uksnap = tmp.join("app.uksnap");
        let report = create_snapshot(&SnapshotOptions {
            input: tmp.join("app.mjs"),
            output: uksnap.clone(),
            mode_js: false,
            force_http: true,
            cache_dir: Some(cache.dir.clone()),
            unikernel_elf: None,
        })
        .expect("vm snapshot of an ES module graph");
        assert_eq!(report.handler_kind, HandlerKind::Http);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let client = reqwest::Client::new();
            for input in [tmp.join("app.mjs"), uksnap.clone()] {
                let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                    input: input.clone(),
                    listen: ([127, 0, 0, 1], 0).into(),
                    workers: 1,
                    cache_dir: Some(cache.dir.clone()),
                    ..Default::default()
                })
                .await
                .unwrap();
                assert_eq!(srv.handler_kind, HandlerKind::Http);
                let base = format!("http://{}", srv.address);
                for round in 1..=2 {
                    let r = client.get(format!("{base}/?name=vm")).send().await.unwrap();
                    assert_eq!(r.headers()["x-count"], round.to_string(), "{input:?}");
                    assert_eq!(r.headers()["x-request"], "true");
                    assert_eq!(r.headers()["x-url"], "true");
                    assert_eq!(r.text().await.unwrap(), "HELLO VM!", "{input:?}");
                }
                let r = client.post(format!("{base}/")).body("+body").send().await.unwrap();
                assert_eq!(r.text().await.unwrap(), "HELLO WORLD!+body");
                let stats = srv.stats();
                assert_eq!(stats.requests, 3);
                assert_eq!(stats.errors, 0);
                srv.shutdown().await.unwrap();
            }
        });
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn vm_serve_binary_streaming_and_async_handlers() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("serve_streaming");
        fs::create_dir_all(&tmp).unwrap();
        let app = tmp.join("app.js");
        fs::write(
            &app,
            r#"
const enc = new TextEncoder();
serve(async (req) => {
  const path = new URL(req.url).pathname;
  if (path === "/echo") {
    const b = await req.bytes();
    return new Response(b, { headers: { "content-type": "application/octet-stream", "x-len": String(b.length) } });
  }
  if (path === "/big") return new Response("x".repeat(200000) + "end");
  if (path === "/sleep") { await new Promise((r) => setTimeout(r, 10)); return Response.json({ slept: true }); }
  if (path === "/sse") {
    let n = 0;
    return new Response(new ReadableStream({
      async pull(c) {
        if (n === 3) { c.close(); return; }
        if (n > 0) await new Promise((r) => setTimeout(r, 40));
        n++;
        c.enqueue(enc.encode("data: " + n + "\n\n"));
      }
    }, { highWaterMark: 0 }), { headers: { "content-type": "text/event-stream" } });
  }
  return Response.json({ ok: true });
});
"#,
        )
        .unwrap();
        let payload: Vec<u8> = (0..128 * 1024u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let client = reqwest::Client::new();
            for (mode, stateless) in [("inline", false), ("stateless", true)] {
                let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                    input: app.clone(),
                    listen: ([127, 0, 0, 1], 0).into(),
                    workers: 1,
                    stateless_reset: stateless,
                    cache_dir: Some(cache.dir.clone()),
                    ..Default::default()
                })
                .await
                .unwrap();
                let base = format!("http://{}", srv.address);
                for round in 0..3 {
                    let r = client.get(format!("{base}/")).send().await.unwrap();
                    assert_eq!(r.text().await.unwrap(), "{\"ok\":true}", "{mode} json #{round}");

                    let r = client.post(format!("{base}/echo")).body(payload.clone()).send().await.unwrap();
                    assert_eq!(r.status(), 200, "{mode} echo");
                    assert_eq!(r.headers()["x-len"], "131072");
                    assert_eq!(r.headers()["content-type"], "application/octet-stream");
                    assert!(r.bytes().await.unwrap() == payload, "{mode} echo body mismatch");

                    let r = client.get(format!("{base}/big")).send().await.unwrap();
                    let text = r.text().await.unwrap();
                    assert_eq!(text.len(), 200_003, "{mode} big");
                    assert!(text.ends_with("xend"));

                    let r = client.get(format!("{base}/sleep")).send().await.unwrap();
                    assert_eq!(r.text().await.unwrap(), "{\"slept\":true}", "{mode} sleep");

                    let t0 = Instant::now();
                    let mut r = client.get(format!("{base}/sse")).send().await.unwrap();
                    let head_ms = t0.elapsed().as_secs_f64() * 1e3;
                    assert_eq!(r.headers()["content-type"], "text/event-stream");
                    let (mut body, mut stamps) = (Vec::new(), Vec::new());
                    while let Some(chunk) = r.chunk().await.unwrap() {
                        stamps.push(t0.elapsed().as_secs_f64() * 1e3);
                        body.extend_from_slice(&chunk);
                    }
                    assert_eq!(body, b"data: 1\n\ndata: 2\n\ndata: 3\n\n", "{mode} sse");
                    let last = *stamps.last().unwrap();
                    if round == 2 {
                        eprintln!("vm serve {mode}: SSE head at {head_ms:.1} ms, chunks at {stamps:.1?} ms");
                    }
                    // Head and the first event arrive a full timer period before the end.
                    assert!(head_ms + 40.0 < last && stamps[0] + 40.0 < last, "{mode} not live: {head_ms} {stamps:?}");
                }
                let stats = srv.shutdown().await.unwrap();
                assert_eq!(stats.errors, 0, "{mode}");
            }
        });
    }

    /// Loopback HTTP burst benchmark: `serve(req => Response.json(...))` and a
    /// raw `__es.module_host` app on in-thread workers (1 `VMEXIT`/request),
    /// stateful and with `--stateless-reset`.
    #[cfg(feature = "http")]
    #[test]
    fn vm_serve_inline_burst_http_benchmark() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("spsc_http_bench");
        fs::create_dir_all(&tmp).unwrap();
        let json_app = tmp.join("json_app.js");
        fs::write(
            &json_app,
            "let hits = 0;\nserve((req) => { hits++; return Response.json({ ok: true, path: new URL(req.url).pathname, m: req.method }); });\n",
        )
        .unwrap();
        let raw_app = tmp.join("raw_app.js");
        fs::write(
            &raw_app,
            "const tbl = new Map();\nfor (let i = 0; i < 128; i++) tbl.set(\"/k/\" + i, \"val-\" + (i * i));\n__es.module_host = (_op, path) => tbl.get(path) || \"miss\";\n",
        )
        .unwrap();

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let client = reqwest::Client::builder().pool_max_idle_per_host(64).build().unwrap();
            let (clients, per_client, workers) = (8usize, 250usize, 2usize);
            for (app, path, expect) in [
                (&json_app, "/bench?k=1", "{\"ok\":true,\"path\":\"/bench\",\"m\":\"GET\"}"),
                (&raw_app, "/k/12", "val-144"),
            ] {
                for (mode, stateless) in [("inline", false), ("stateless", true)] {
                    let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                        input: app.clone(),
                        listen: ([127, 0, 0, 1], 0).into(),
                        workers,
                        stateless_reset: stateless,
                        cache_dir: Some(cache.dir.clone()),
                        queue_capacity: 1024,
                        ..Default::default()
                    })
                    .await
                    .unwrap();
                    assert!(!srv.spsc);
                    let url = format!("http://{}{path}", srv.address);
                    for _ in 0..16 {
                        let r = client.get(&url).send().await.unwrap();
                        assert_eq!(r.text().await.unwrap(), expect);
                    }
                    let warm = srv.stats();
                    let t = Instant::now();
                    let mut tasks = Vec::new();
                    for _ in 0..clients {
                        let (c, url) = (client.clone(), url.clone());
                        tasks.push(tokio::spawn(async move {
                            let mut lats = Vec::with_capacity(per_client);
                            for _ in 0..per_client {
                                let t0 = Instant::now();
                                let r = c.get(&url).send().await.unwrap();
                                assert_eq!(r.status(), 200);
                                assert_eq!(r.text().await.unwrap(), expect);
                                lats.push(t0.elapsed().as_micros() as u64);
                            }
                            lats
                        }));
                    }
                    let mut lats = Vec::new();
                    for task in tasks {
                        lats.extend(task.await.unwrap());
                    }
                    let dt = t.elapsed().as_secs_f64();
                    lats.sort_unstable();
                    let mid = srv.stats();
                    let stats = srv.shutdown().await.unwrap();
                    let reqs = (mid.requests - warm.requests) as f64;
                    let burst_exits = (mid.total_exits - warm.total_exits) as f64;
                    eprintln!(
                        "HTTP {:>8} {:>9} ({workers} workers, {clients}x{per_client}): {:.0} req/s, e2e p50={} p99={} us, \
                         avg_vm_service={:.1} us, burst exits/req={:.4}, total exits/req={:.4}, avg_reset={:.1} us",
                        app.file_stem().unwrap().to_string_lossy(),
                        mode,
                        reqs / dt,
                        pct(&lats, 50),
                        pct(&lats, 99),
                        (mid.total_kvm_run_us - warm.total_kvm_run_us) as f64 / reqs,
                        burst_exits / reqs,
                        stats.total_exits as f64 / stats.requests as f64,
                        if stats.resets > 0 { stats.total_reset_us as f64 / stats.resets as f64 } else { 0.0 },
                    );
                    assert_eq!(stats.errors, 0);
                    assert_eq!(stats.requests, (clients * per_client + 16) as u64);
                    if stateless {
                        assert_eq!(stats.total_exits, stats.requests, "{mode}");
                    } else {
                        // Batch turns answer several requests per exit.
                        assert!(stats.total_exits <= stats.requests, "{mode}");
                    }
                }
            }
        });
    }

    #[cfg(feature = "http")]
    #[test]
    fn vm_serve_live_http_serve_api_export_default_uksnap_and_stateless_reset() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("serve_tests");
        fs::create_dir_all(&tmp).unwrap();

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let client = reqwest::Client::new();

            // --- Part A: `serve(req => new Response(...))` + stateful counter + POST JSON ---
            let serve_js = tmp.join("api_serve.js");
            fs::write(
                &serve_js,
                r##"
const lookup = new Map();
for (let i = 0; i < 200; i++) lookup.set("item-" + i, i * 3 + 1);
let hits = 0;

serve(async (req) => {
  hits += 1;
  const u = new URL(req.url);
  if (req.method === "POST" && u.pathname === "/echo") {
    const body = await req.text();
    return Response.json(
      { echoed: body, header: req.headers.get("x-tenant"), hits },
      { status: 201, headers: { "x-vm": "offscript-kvm" } }
    );
  }
  const key = u.searchParams.get("k") || "item-0";
  return new Response(
    key + "=" + (lookup.get(key) ?? -1) + "#" + hits,
    { status: 200, headers: { "x-vm": "offscript-kvm" } }
  );
});
"##,
            )
            .unwrap();

            let server = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: serve_js.clone(),
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                stateless_reset: false,
                mode_js: false,
                cache_dir: Some(cache.dir.clone()),
                unikernel_elf: None,
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting VmHttpServer for serve() app");
            let addr = server.address;
            assert_eq!(server.handler_kind, HandlerKind::Http);

            let r1 = client
                .get(format!("http://{addr}/lookup?k=item-10"))
                .send()
                .await
                .unwrap();
            assert_eq!(r1.status(), 200);
            assert_eq!(r1.headers().get("x-vm").unwrap(), "offscript-kvm");
            assert_eq!(r1.text().await.unwrap(), "item-10=31#1");

            let r2 = client
                .get(format!("http://{addr}/lookup?k=item-42"))
                .send()
                .await
                .unwrap();
            assert_eq!(r2.status(), 200);
            assert_eq!(r2.text().await.unwrap(), "item-42=127#2");

            let r3 = client
                .post(format!("http://{addr}/echo"))
                .header("x-tenant", "acme-corp")
                .body("hello-kvm-body")
                .send()
                .await
                .unwrap();
            assert_eq!(r3.status(), 201);
            let json_val: serde_json::Value =
                serde_json::from_str(&r3.text().await.unwrap()).unwrap();
            assert_eq!(json_val["echoed"], "hello-kvm-body");
            assert_eq!(json_val["header"], "acme-corp");
            assert_eq!(json_val["hits"], 3);

            let stats_a = server.shutdown().await.unwrap();
            eprintln!("vm serve (serve() stateful) stats: {stats_a:?}");
            assert_eq!(stats_a.requests, 3);
            assert_eq!(stats_a.errors, 0);
            assert!(!stats_a.spsc);
            assert_eq!(stats_a.total_exits, 3, "one VMEXIT per settled request");

            // --- Part B: Snapshot HTTP server -> `.uksnap`, then serve `.uksnap` with `--stateless-reset` & 2 pinned workers ---
            let serve_snap = tmp.join("api_serve.uksnap");
            let snap_rep = create_snapshot(&SnapshotOptions {
                input: serve_js,
                output: serve_snap.clone(),
                mode_js: false,
                force_http: false,
                cache_dir: Some(cache.dir.clone()),
                unikernel_elf: None,
            })
            .expect("snapshotting serve() HTTP app to .uksnap");
            assert_eq!(snap_rep.handler_kind, HandlerKind::Http);

            let stateless_srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: serve_snap,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 2,
                stateless_reset: true,
                mode_js: false,
                cache_dir: Some(cache.dir.clone()),
                unikernel_elf: None,
                queue_capacity: 128,
                ..Default::default()
            })
            .await
            .expect("starting VmHttpServer from .uksnap with --stateless-reset");
            let addr_b = stateless_srv.address;

            let mut lats = Vec::with_capacity(40);
            let t_bench = Instant::now();
            for _ in 0..40 {
                let t0 = Instant::now();
                let resp = client
                    .get(format!("http://{addr_b}/lookup?k=item-7"))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(resp.status(), 200);
                let text = resp.text().await.unwrap();
                // Stateless delta reset MUST reset `hits` back to 0 every request -> always `#1`!
                assert_eq!(text, "item-7=22#1");
                lats.push(t0.elapsed().as_micros() as u64);
            }
            let elapsed = t_bench.elapsed().as_secs_f64();
            lats.sort_unstable();
            let stats_b = stateless_srv.shutdown().await.unwrap();
            eprintln!(
                "vm serve (.uksnap + --stateless-reset, 2 workers): 40 reqs in {:.2} ms ({:.0} req/s), e2e p50={} us, avg_kvm_run={:.1} us, avg_reset={:.1} us, exits={}",
                elapsed * 1000.0,
                40.0 / elapsed,
                lats[lats.len() / 2],
                stats_b.total_kvm_run_us as f64 / stats_b.requests as f64,
                stats_b.total_reset_us as f64 / stats_b.resets as f64,
                stats_b.total_exits,
            );
            assert_eq!(stats_b.requests, 40);
            assert_eq!(stats_b.resets, 40);
            assert_eq!(stats_b.total_exits, 40);

            // --- Part C: `export default { fetch(req) }` TypeScript server (`--mode js`) ---
            let workers_ts = tmp.join("worker_default.ts");
            fs::write(
                &workers_ts,
                r#"
export default {
  fetch(req: Request): Response {
    const url = new URL(req.url);
    return Response.json({
      runtime: "offscript-unikernel",
      path: url.pathname,
      greeting: "hi " + (url.searchParams.get("name") || "world"),
    });
  },
};
"#,
            )
            .unwrap();

            let ts_srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: workers_ts,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                stateless_reset: false,
                mode_js: true,
                cache_dir: Some(cache.dir.clone()),
                unikernel_elf: None,
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting VmHttpServer for export default TS");
            let addr_c = ts_srv.address;

            let rc = client
                .get(format!("http://{addr_c}/hello?name=kvm"))
                .send()
                .await
                .unwrap();
            assert_eq!(rc.status(), 200);
            let j: serde_json::Value =
                serde_json::from_str(&rc.text().await.unwrap()).unwrap();
            assert_eq!(j["runtime"], "offscript-unikernel");
            assert_eq!(j["path"], "/hello");
            assert_eq!(j["greeting"], "hi kvm");

            let stats_c = ts_srv.shutdown().await.unwrap();
            assert_eq!(stats_c.requests, 1);
            assert!(stats_c.total_exits <= 1);

            // --- Part D: Concurrent 4-worker loopback HTTP benchmark (serve() & raw __es.module_host) ---
            let raw_js = tmp.join("raw_loop.js");
            fs::write(
                &raw_js,
                r#"
const tbl = new Map();
for (let i = 0; i < 128; i++) tbl.set("/k/" + i, "val-" + (i * i));
__es.module_host = (_op, path) => tbl.get(path) || "miss";
"#,
            )
            .unwrap();
            let raw_srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: raw_js,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 4,
                stateless_reset: false,
                mode_js: false,
                cache_dir: Some(cache.dir.clone()),
                unikernel_elf: None,
                queue_capacity: 256,
                ..Default::default()
            })
            .await
            .expect("starting 4-worker raw VmHttpServer");
            let addr_d = raw_srv.address;
            assert_eq!(raw_srv.handler_kind, HandlerKind::Raw);

            // Warm all 4 workers, then run 400 concurrent requests across 8 tasks.
            for _ in 0..8 {
                let r = client.get(format!("http://{addr_d}/k/7")).send().await.unwrap();
                assert_eq!(r.text().await.unwrap(), "val-49");
            }
            let t_conc = Instant::now();
            let mut tasks = Vec::new();
            for _ in 0..8 {
                let c = client.clone();
                let url = format!("http://{addr_d}/k/12");
                tasks.push(tokio::spawn(async move {
                    let mut lats = Vec::with_capacity(50);
                    for _ in 0..50 {
                        let t0 = Instant::now();
                        let resp = c.get(&url).send().await.unwrap();
                        assert_eq!(resp.status(), 200);
                        let body = resp.text().await.unwrap();
                        assert_eq!(body, "val-144");
                        lats.push(t0.elapsed().as_micros() as u64);
                    }
                    lats
                }));
            }
            let mut all_lats = Vec::with_capacity(400);
            for t in tasks {
                all_lats.extend(t.await.unwrap());
            }
            let dt = t_conc.elapsed().as_secs_f64();
            all_lats.sort_unstable();
            let stats_d = raw_srv.shutdown().await.unwrap();
            eprintln!(
                "vm serve (4 pinned workers, 8 clients, 400 reqs): {:.0} req/s, e2e p50={} us p99={} us, avg_kvm_run={:.1} us, exits={}/{}",
                400.0 / dt,
                all_lats[all_lats.len() / 2],
                all_lats[(all_lats.len() * 99) / 100],
                stats_d.total_kvm_run_us as f64 / stats_d.requests as f64,
                stats_d.total_exits,
                stats_d.requests,
            );
            assert_eq!(stats_d.errors, 0);
            assert!(stats_d.total_exits <= stats_d.requests);
        });
    }

    #[cfg(feature = "http")]
    #[test]
    fn vm_serve_epoch_reset_multi_epoch_isolation_and_fallback() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("epoch_reset_tests");
        fs::create_dir_all(&tmp).unwrap();

        let app_js = tmp.join("epoch_app.js");
        fs::write(
            &app_js,
            r#"
let epochHits = 0;
serve((req) => {
  epochHits += 1;
  const u = new URL(req.url);
  if (u.pathname === "/huge") {
    // Allocate > 5 MiB of short-lived JS objects/strings in a single turn to
    // exceed the 4 MiB bump arena and verify safe Wasmtime GC fallback.
    let acc = 0;
    for (let i = 0; i < 6000; i++) {
      const s = "payload-" + i + "-" + "x".repeat(512);
      const arr = [s, i, i + 1, i + 2];
      acc += arr[0].length;
    }
    return new Response("huge:" + epochHits + ":" + acc);
  }
  if (u.pathname === "/alloc") {
    // Moderate ~256 KiB per-request allocation for adaptive watermark tests.
    let n = 0;
    for (let i = 0; i < 400; i++) {
      const s = "item-" + i + "-" + "y".repeat(256);
      n += s.length;
    }
    return new Response("alloc:" + epochHits + ":" + n);
  }
  return new Response("hit:" + epochHits);
});
"#,
        )
        .unwrap();

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let client = reqwest::Client::new();

            // Part 1: Fixed epoch of K=4 requests with 4 MiB bump arena:
            //   - Normal epochs run with 0 tracing GCs and reset cleanly after 4 reqs.
            //   - Single oversized turn (/huge) safely falls back to tracing GC, returns 200,
            //     counts as fallback_gc_resets, and resets immediately afterward.
            let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: app_js.clone(),
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                epoch_reset: Some(4),
                gc_heap_mib: Some(4),
                cache_dir: Some(cache.dir.clone()),
                unikernel_elf: None,
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting epoch-reset VmHttpServer (K=4)");
            let addr = srv.address;

            // Epoch 1: state accumulates across 4 requests, then surgical RESET_DIRTY fires.
            for expected in 1..=4 {
                let r = client.get(format!("http://{addr}/inc")).send().await.unwrap();
                assert_eq!(r.status(), 200);
                assert_eq!(r.text().await.unwrap(), format!("hit:{expected}"));
            }
            // Epoch 2, request 1: zero state bleed across epoch boundary -> counter restarts at 1!
            let r = client.get(format!("http://{addr}/inc")).send().await.unwrap();
            assert_eq!(r.status(), 200);
            assert_eq!(r.text().await.unwrap(), "hit:1");

            // Epoch 2, request 2: oversized single turn exceeds 4 MiB bump arena -> safe GC fallback!
            let r = client.get(format!("http://{addr}/huge")).send().await.unwrap();
            assert_eq!(r.status(), 200);
            let body = r.text().await.unwrap();
            assert!(body.starts_with("huge:2:"), "unexpected /huge reply: {body}");

            // Post-fallback request: immediate surgical reset means counter is back at 1!
            let r = client.get(format!("http://{addr}/inc")).send().await.unwrap();
            assert_eq!(r.status(), 200);
            assert_eq!(r.text().await.unwrap(), "hit:1");

            let stats = srv.shutdown().await.unwrap();
            assert_eq!(stats.errors, 0);
            assert_eq!(stats.requests, 7);
            assert!(
                stats.resets >= 2,
                "expected at least epoch-boundary + fallback resets, got {}",
                stats.resets
            );
            assert!(
                stats.fallback_gc_resets >= 1,
                "expected fallback_gc_resets >= 1 after /huge, got {}",
                stats.fallback_gc_resets
            );

            // Part 2: Adaptive watermark (`--epoch-reset auto`) with 8 MiB arena:
            // triggers surgical RESET_DIRTY before any tracing GC occurs!
            let auto_srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: app_js,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                epoch_reset: Some(0),
                gc_heap_mib: Some(8),
                cache_dir: Some(cache.dir.clone()),
                unikernel_elf: None,
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting adaptive epoch-reset VmHttpServer");
            let auto_addr = auto_srv.address;

            let mut saw_reset_back_to_one = false;
            for i in 0..35 {
                let r = client
                    .get(format!("http://{auto_addr}/alloc"))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), 200);
                let text = r.text().await.unwrap();
                if i > 0 && text.starts_with("alloc:1:") {
                    saw_reset_back_to_one = true;
                }
            }
            let auto_stats = auto_srv.shutdown().await.unwrap();
            assert_eq!(auto_stats.errors, 0);
            assert!(
                saw_reset_back_to_one,
                "adaptive watermark should have reset epoch state at least once"
            );
            assert!(
                auto_stats.resets >= 1,
                "expected watermark resets >= 1, got {}",
                auto_stats.resets
            );
            assert_eq!(
                auto_stats.gc_minors, 0,
                "adaptive epoch bump should incur 0 minor GCs"
            );
            assert_eq!(
                auto_stats.gc_fulls, 0,
                "adaptive epoch bump should incur 0 full GCs"
            );
            assert_eq!(auto_stats.fallback_gc_resets, 0);
        });
    }

    #[cfg(feature = "http")]
    #[test]
    fn vm_serve_turn_boundary_gc_zero_full_collections() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("turn_gc_tests");
        fs::create_dir_all(&tmp).unwrap();

        let ssr_js = tmp.join("turn_gc_ssr.js");
        fs::write(
            &ssr_js,
            r#"
const items = Array.from({ length: 24 }, (_, i) => ({ id: i, name: "Plan-" + i }));
let reqCount = 0;
serve((req) => {
  reqCount += 1;
  const u = new URL(req.url);
  const tag = u.searchParams.get("t") || "a";
  let out = "<!doctype html><ul>";
  for (let round = 0; round < 16; round++) {
    const mapped = items.map((it) => ({
      html: "<li data-t='" + tag + "'>" + it.name + ":" + round + "</li>",
      len: it.name.length + round,
    }));
    if (round === 0) {
      for (let i = 0; i < mapped.length; i++) out += mapped[i].html;
    }
  }
  out += "</ul>#" + reqCount;
  return new Response(out, { headers: { "content-type": "text/html" } });
});
"#,
        )
        .unwrap();

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let client = reqwest::Client::new();
            let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: ssr_js,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                gc_heap_mib: Some(16),
                turn_boundary_gc: Some(true),
                cache_dir: Some(cache.dir.clone()),
                unikernel_elf: None,
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting turn-gc VmHttpServer");
            let addr = srv.address;

            for i in 1..=80 {
                let r = client
                    .get(format!("http://{addr}/ssr?t=v{i}"))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), 200);
                let body = r.text().await.unwrap();
                assert!(body.ends_with(&format!("#{i}")), "bad body on req {i}");
            }
            let stats = srv.shutdown().await.unwrap();
            assert_eq!(stats.errors, 0);
            assert_eq!(stats.requests, 80);
            assert_eq!(
                stats.gc_fulls, 0,
                "turn-boundary minor GC should avoid full Mark-Compact collections"
            );
            assert!(
                stats.gc_minors >= 1,
                "expected at least one turn-boundary minor GC, got {}",
                stats.gc_minors
            );
        });
    }

    #[cfg(feature = "http")]
    #[test]
    fn vm_serve_whole_program_script_module_and_stateless_reset() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let tmp = std::env::temp_dir()
                .join(format!("offscript_vm_whole_serve_{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();
            let cache_dir = tmp.join("cache");

            // 1. Multi-file ES module graph with `export default { fetch }` + stateful counter.
            let helper_mjs = tmp.join("format.mjs");
            fs::write(
                &helper_mjs,
                r#"
export function formatGreeting(who, count) {
  return `whole:${who}#${count}`;
}
"#,
            )
            .unwrap();
            let entry_mjs = tmp.join("entry.mjs");
            fs::write(
                &entry_mjs,
                r#"
import { formatGreeting } from "./format.mjs";
let hits = 0;
export default {
  fetch(req) {
    hits += 1;
    const url = new URL(req.url);
    const who = url.searchParams.get("who") || "world";
    return new Response(formatGreeting(who, hits), {
      headers: { "x-mode": "whole-program" },
    });
  },
};
"#,
            )
            .unwrap();

            let client = reqwest::Client::builder().no_proxy().build().unwrap();

            // Cold build + serve (2 workers, constant linear memory).
            let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: entry_mjs.clone(),
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                stateless_reset: false,
                whole_program: true,
                legacy_linear_memory: false,
                mode_js: false,
                cache_dir: Some(cache_dir.clone()),
                unikernel_elf: None,
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting whole-program ES module VmHttpServer");
            assert_eq!(srv.handler_kind, HandlerKind::Http);
            assert!(srv.variant_http, "ES module graph should compile as Variant::Http");
            let r1 = client.get(format!("http://{}/?who=ring", srv.address)).send().await.unwrap();
            assert_eq!(r1.status(), 200);
            assert_eq!(r1.headers().get("x-mode").unwrap(), "whole-program");
            assert_eq!(r1.text().await.unwrap(), "whole:ring#1");
            let r2 = client.get(format!("http://{}/?who=ring", srv.address)).send().await.unwrap();
            assert_eq!(r2.text().await.unwrap(), "whole:ring#2");
            let stats1 = srv.shutdown().await.unwrap();
            assert_eq!(stats1.requests, 2);

            // Warm cache hit + `--stateless-reset`: `hits` MUST reset to 1 on every request.
            let stateless = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: entry_mjs.clone(),
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                stateless_reset: true,
                whole_program: true,
                legacy_linear_memory: false,
                mode_js: false,
                cache_dir: Some(cache_dir.clone()),
                unikernel_elf: None,
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("restarting whole-program server from cache with --stateless-reset");
            assert!(stateless.variant_http, "cached metadata should preserve variant_http=true");
            for _ in 0..3 {
                let r = client
                    .get(format!("http://{}/?who=reset", stateless.address))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), 200);
                assert_eq!(r.text().await.unwrap(), "whole:reset#1");
            }
            let stats2 = stateless.shutdown().await.unwrap();
            assert_eq!(stats2.requests, 3);
            assert_eq!(stats2.resets, 3);

            // Single-file JS script + `--legacy-linear-memory` A/B mode.
            let script_js = tmp.join("script.js");
            fs::write(
                &script_js,
                r#"
serve((req) => Response.json({ ok: true, path: new URL(req.url).pathname }));
"#,
            )
            .unwrap();
            let leg = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: script_js,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                stateless_reset: false,
                whole_program: true,
                legacy_linear_memory: true,
                mode_js: false,
                cache_dir: Some(cache_dir.clone()),
                unikernel_elf: None,
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting whole-program script with --legacy-linear-memory");
            assert!(leg.variant_http, "classic serve() script should compile as Variant::Http");
            let r3 = client.get(format!("http://{}/ping", leg.address)).send().await.unwrap();
            assert_eq!(r3.status(), 200);
            let j: serde_json::Value = serde_json::from_str(&r3.text().await.unwrap()).unwrap();
            assert_eq!(j["ok"], true);
            assert_eq!(j["path"], "/ping");
            let _ = leg.shutdown().await.unwrap();

            let _ = fs::remove_dir_all(&tmp);
        });
    }

    #[cfg(feature = "http")]
    #[test]
    fn vm_serve_lazy_vmrequest_json_text_and_async_fast_path() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("vmrequest_fastpath_tests");
        fs::create_dir_all(&tmp).unwrap();

        // Eligible for lazy `VmRequest` (no `Request`/`fetch`/`globalThis`/`.constructor` refs).
        let app_js = tmp.join("lazy_app.js");
        fs::write(
            &app_js,
            r#"
serve((req) => {
  const url = new URL(req.url);
  if (url.pathname === "/json-ok") {
    return (async () => {
      const before = req.bodyUsed;
      const data = await req.json();
      const after = req.bodyUsed;
      const hdr = req.headers.get("x-tag") || "";
      let doubleErr = "";
      try {
        await req.json();
      } catch (e) {
        doubleErr = e && e.name ? e.name : String(e);
      }
      let cloneErr = "";
      try {
        req.clone();
      } catch (e) {
        cloneErr = e && e.name ? e.name : String(e);
      }
      return Response.json({ before, after, name: data.name, n: data.n, hdr, doubleErr, cloneErr });
    })();
  }
  if (url.pathname === "/text-ok") {
    return (async () => {
      const before = req.bodyUsed;
      const body = await req.text();
      const after = req.bodyUsed;
      let secondErr = "";
      try {
        await req.text();
      } catch (e) {
        secondErr = e && e.name ? e.name : String(e);
      }
      return Response.json({ before, after, body, secondErr });
    })();
  }
  if (url.pathname === "/json-bad") {
    return (async () => {
      let err1 = "";
      try {
        await req.json();
      } catch (e) {
        err1 = e && e.name ? e.name : String(e);
      }
      const after = req.bodyUsed;
      let err2 = "";
      try {
        await req.text();
      } catch (e) {
        err2 = e && e.name ? e.name : String(e);
      }
      return Response.json({ err1, after, err2 });
    })();
  }
  if (url.pathname === "/get-empty") {
    return (async () => {
      const t1 = await req.text();
      const used1 = req.bodyUsed;
      const t2 = await req.text();
      const used2 = req.bodyUsed;
      return Response.json({ t1, used1, t2, used2 });
    })();
  }
  if (url.pathname === "/async-reject") {
    return (async () => {
      await Promise.resolve();
      throw new Error("boom-async");
    })();
  }
  if (url.pathname === "/async-timer") {
    return new Promise((resolve) => {
      setTimeout(() => resolve(new Response("after-timer")), 5);
    });
  }
  if (url.pathname === "/custom-thenable") {
    return {
      then(resolve) {
        resolve(new Response("from-thenable"));
      },
    };
  }
  return new Response("ok");
});
"#,
        )
        .unwrap();

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: app_js,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                cache_dir: Some(cache.dir.clone()),
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting lazy VmRequest test server");
            let addr = srv.address;

            // 1. Lazy VmRequest.json() + bodyUsed + headers after json() + double-read & clone rejection.
            let r = client
                .post(format!("http://{addr}/json-ok"))
                .header("content-type", "application/json")
                .header("x-tag", "fast-v4")
                .body(r#"{"name":"offscript","n":42}"#)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            let j: serde_json::Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
            assert_eq!(j["before"], false);
            assert_eq!(j["after"], true);
            assert_eq!(j["name"], "offscript");
            assert_eq!(j["n"], 42);
            assert_eq!(j["hdr"], "fast-v4");
            assert_eq!(j["doubleErr"], "TypeError");
            assert_eq!(j["cloneErr"], "TypeError");

            // 2. Lazy VmRequest.text() + bodyUsed + double-read rejection.
            let r = client
                .post(format!("http://{addr}/text-ok"))
                .body("hello-lazy-text")
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            let j: serde_json::Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
            assert_eq!(j["before"], false);
            assert_eq!(j["after"], true);
            assert_eq!(j["body"], "hello-lazy-text");
            assert_eq!(j["secondErr"], "TypeError");

            // 3. Invalid JSON rejects with SyntaxError, marks bodyUsed=true, and rejects second read with TypeError.
            let r = client
                .post(format!("http://{addr}/json-bad"))
                .body("{not-valid-json")
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            let j: serde_json::Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
            assert_eq!(j["err1"], "SyntaxError");
            assert_eq!(j["after"], true);
            assert_eq!(j["err2"], "TypeError");

            // 4. GET request (null body): text() succeeds twice, bodyUsed stays false.
            let r = client
                .get(format!("http://{addr}/get-empty"))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            let j: serde_json::Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
            assert_eq!(j["t1"], "");
            assert_eq!(j["used1"], false);
            assert_eq!(j["t2"], "");
            assert_eq!(j["used2"], false);

            // 5. Rejected native Promise in zero-closure async fast path -> 500 with message.
            let r = client
                .get(format!("http://{addr}/async-reject"))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 500);
            assert!(r.text().await.unwrap().contains("boom-async"));

            // 6. Genuinely pending Promise (timer) falls back cleanly to tracker & resolves.
            let r = client
                .get(format!("http://{addr}/async-timer"))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            assert_eq!(r.text().await.unwrap(), "after-timer");

            // 7. Custom user thenable bypasses Promise fast path and invokes custom `.then`.
            let r = client
                .get(format!("http://{addr}/custom-thenable"))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            assert_eq!(r.text().await.unwrap(), "from-thenable");

            let stats = srv.shutdown().await.unwrap();
            assert_eq!(stats.errors, 0);
            assert_eq!(stats.requests, 7);
        });
    }

    #[cfg(feature = "http")]
    #[test]
    fn vm_serve_whole_program_variant_http_matrix_and_fallbacks() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let tmp = std::env::temp_dir()
                .join(format!("offscript_vm_variant_http_matrix_{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();
            let cache_dir = tmp.join("cache");

            // 1. Multi-file ES module `export default { fetch(req) }` exercising:
            //    query params, custom + Latin-1 headers, POST JSON (`await req.json()`),
            //    small/bulk/multi-chunk binary `Uint8Array` payloads (`req.bytes()`,
            //    `req.arrayBuffer()`), `atob`/`btoa`, non-200 statuses (201, 204, 404, 503, 500),
            //    async Promise + `setTimeout` timer handlers (including unused timer race cleanup),
            //    concurrent FSQ2 micro-batching, and `--epoch-reset`.
            let codec_mjs = tmp.join("codec.mjs");
            fs::write(
                &codec_mjs,
                r#"
export function xorBytes(u8, mask) {
  const out = new Uint8Array(u8.length);
  for (let i = 0; i < u8.length; i++) out[i] = u8[i] ^ mask;
  return out;
}
export function summarizeQuery(url) {
  const entries = [];
  for (const [k, v] of url.searchParams) entries.push(`${k}=${v}`);
  return entries.join("&");
}
"#,
            )
            .unwrap();

            let app_mjs = tmp.join("matrix_app.mjs");
            fs::write(
                &app_mjs,
                r#"
import { xorBytes, summarizeQuery } from "./codec.mjs";

let startupRan = false;
setTimeout(() => { startupRan = true; }, 0);
let counter = 0;
let pressureCalls = 0;
let tracked, observed, restore;

export default {
  async fetch(req) {
    counter += 1;
    const url = new URL(req.url);
    const p = url.pathname;

    if (p === "/pressure") {
      // Each body fits in a fresh 2 MiB slot, but a pair never fits together.
      const tag = url.searchParams.get("tag");
      pressureCalls += 1;
      const padding = url.searchParams.get("bulk") === "1" ? 1048576 - tag.length : 1048576;
      return new Response(tag + "x".repeat(padding), {
        headers: { "x-calls": String(pressureCalls) },
      });
    }

    if (p === "/buffered") {
      const mode = url.searchParams.get("mode");
      const backing = new TextEncoder().encode("!" + "x".repeat(131072) + "!");
      const view = backing.slice(1, 131073);
      const payload = mode === "proxy" ? new Proxy(view, {
        getOwnPropertyDescriptor(target, key) {
          observed += "D";
          return Object.getOwnPropertyDescriptor(target, key);
        },
      }) : view;
      const response = new Response(payload, { headers: { "x-snapshot": "early" } });
      tracked = response;
      observed = "";
      const stream = response.body;
      const headers = response.headers;
      if (mode === "view") {
        const queue = stream._queue;
        restore = () => {
          if (stream._queue !== queue || queue.length !== 0) observed += "!";
        };
      }
      if (mode === "shift") {
        const original = stream._queue.shift;
        stream._queue.shift = function () {
          observed += "S" + this[0].byteLength;
          return original.call(this);
        };
      }
      if (mode === "headers") {
        Object.defineProperty(response, "headers", { get() { observed += "H"; return headers; } });
      }
      if (mode === "source") {
        const proto = Object.getPrototypeOf(stream);
        Object.defineProperty(proto, "_source", {
          configurable: true,
          get() { observed += "S"; return undefined; },
        });
        restore = () => { delete proto._source; };
      }
      if (mode === "queue") {
        stream._queue = new Proxy(stream._queue, {
          getOwnPropertyDescriptor(target, key) {
            observed += "Q";
            return Object.getOwnPropertyDescriptor(target, key);
          },
        });
      }
      if (mode === "open") {
        const original = stream.getReader;
        stream.getReader = function () { observed += "O"; return original.call(this); };
      }
      if (mode === "read") {
        const original = stream._read;
        stream._read = function () { observed += "R"; return original.call(this); };
      }
      if (mode === "slice") {
        const original = view.slice;
        view.slice = function (a, b) { observed += "V"; return original.call(this, a, b); };
      }
      // This job runs between the response head and the first body pull.
      Promise.resolve().then(() => 0).then(() => {
        observed += stream.locked && !response.bodyUsed ? "L" : "!";
        headers.set("x-snapshot", "late");
        if (mode === "promise") {
          const original = Promise.resolve;
          Promise.resolve = function (value) {
            if (value && typeof value.done === "boolean") observed += "P";
            return original.call(this, value);
          };
          restore = () => { Promise.resolve = original; };
        }
        if (mode === "create") {
          const original = Object.create, proto = Object.getPrototypeOf(view);
          Object.create = function (base) {
            if (base === proto) observed += "C";
            return original.apply(this, arguments);
          };
          restore = () => { Object.create = original; };
        }
        if (mode === "species") {
          const key = Symbol.species;
          const original = Object.getOwnPropertyDescriptor(Promise, key);
          Object.defineProperty(Promise, key, {
            configurable: true,
            get() { observed += "S"; return Promise; },
          });
          restore = () => { Object.defineProperty(Promise, key, original); };
        }
        if (mode === "prototype") {
          const proto = Object.getPrototypeOf(stream);
          const original = Object.getOwnPropertyDescriptor(proto, "_read");
          Object.defineProperty(proto, "_read", {
            configurable: true,
            get() { observed += "R"; return original.value; },
          });
          // An accessor descriptor has no own value. A guard must not
          // fall through to an inherited getter while examining it.
          Object.defineProperty(Object.prototype, "value", {
            configurable: true,
            get() { observed += "!"; return original.value; },
          });
          restore = () => {
            delete Object.prototype.value;
            Object.defineProperty(proto, "_read", original);
          };
        }
        backing.set(1, 65);
        backing.set(131072, 90);
        if (mode === "cancel") stream.cancel();
      });
      return response;
    }
    if (p === "/buffered-state") {
      if (restore) { restore(); restore = undefined; }
      return new Response(observed + "|" + tracked.body.locked + "|" + tracked.bodyUsed);
    }

    if (p === "/query-headers") {
      const hdrPairs = [];
      for (const [k, v] of req.headers) {
        if (k.startsWith("x-in-")) hdrPairs.push(`${k}:${v}`);
      }
      const b64 = btoa(atob("b2Zmc2NyaXB0"));
      const h = new Headers([
        ["x-out-tag", req.headers.get("x-in-tag") || "none"],
        ["x-latin1", req.headers.get("x-in-latin") || ""],
        ["set-cookie", "a=1"],
        ["set-cookie", "b=2"],
      ]);
      return Response.json(
        {
          startupRan,
          counter,
          method: req.method,
          query: summarizeQuery(url),
          hdrPairs,
          b64,
          cookies: h.getSetCookie().length,
        },
        { status: 201, headers: h },
      );
    }

    if (p === "/json") {
      const payload = await req.json();
      return Response.json({
        ok: true,
        counter,
        name: payload.name,
        doubled: payload.n * 2,
        bodyUsed: req.bodyUsed,
      });
    }

    if (p === "/bin-bytes") {
      const mask = Number(url.searchParams.get("mask") || "90") & 255;
      const incoming = await req.bytes();
      if (!(incoming instanceof Uint8Array)) {
        throw new TypeError("req.bytes() must return Uint8Array");
      }
      const out = xorBytes(incoming, mask);
      return new Response(out, {
        status: 200,
        headers: {
          "content-type": "application/octet-stream",
          "x-byte-len": String(out.byteLength),
        },
      });
    }

    if (p === "/bin-ab") {
      const ab = await req.arrayBuffer();
      const view = new Uint8Array(ab).subarray(2, ab.byteLength - 2);
      return new Response(view, {
        headers: { "content-type": "application/octet-stream" },
      });
    }

    if (p === "/status") {
      const code = Number(url.searchParams.get("code") || "200");
      if (code === 204) {
        return new Response(null, { status: 204, headers: { "x-empty": "yes" } });
      }
      if (code === 500) {
        throw new Error("intentional-500-trap");
      }
      return new Response(`status:${code}`, {
        status: code,
        headers: { "x-code": String(code) },
      });
    }

    if (p === "/async-timer") {
      const ms = Number(url.searchParams.get("ms") || "5");
      // Race against a longer timer that stays unfired when the response completes,
      // verifying guest timer cleanup leaves 0 leaked `__fsTimers` entries.
      const val = await Promise.race([
        new Promise((resolve) => setTimeout(() => resolve(`slept:${ms}#${counter}`), ms)),
        new Promise((resolve) => setTimeout(() => resolve("slow-loser"), 5000)),
      ]);
      return new Response(val, { headers: { "x-timer-count": String(__fsTimerCount) } });
    }

    return new Response("not-found", { status: 404 });
  },
};
"#,
            )
            .unwrap();

            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: app_mjs.clone(),
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                whole_program: true,
                cache_dir: Some(cache_dir.clone()),
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting Variant::Http ES module matrix server");
            assert_eq!(srv.handler_kind, HandlerKind::Http);
            assert!(srv.variant_http, "matrix ES module must use Variant::Http");
            let addr = srv.address;

            // A. Query params, custom headers, Latin-1 header round-trip, Set-Cookie, 201 status.
            let r = client
                .get(format!("http://{addr}/query-headers?alpha=1&beta=two%20words"))
                .header("x-in-tag", "opt1b")
                .header(
                    "x-in-latin",
                    reqwest::header::HeaderValue::from_bytes(b"caf\xe9").unwrap(),
                )
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 201);
            assert_eq!(r.headers().get("x-out-tag").unwrap(), "opt1b");
            assert_eq!(r.headers().get("x-latin1").unwrap().as_bytes(), b"caf\xe9");
            let set_cookies: Vec<_> = r
                .headers()
                .get_all("set-cookie")
                .iter()
                .map(|v| v.to_str().unwrap().to_owned())
                .collect();
            assert_eq!(set_cookies, vec!["a=1", "b=2"]);
            let j: serde_json::Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
            assert_eq!(j["startupRan"], true);
            assert_eq!(j["counter"], 1);
            assert_eq!(j["query"], "alpha=1&beta=two words");
            assert_eq!(j["b64"], "b2Zmc2NyaXB0");
            assert_eq!(j["cookies"], 2);

            // B. POST JSON (`await req.json()`), both < 1 KiB and >= 1 KiB (BulkTransfer ingress).
            let large_name = "z".repeat(1500);
            let r = client
                .post(format!("http://{addr}/json"))
                .header("content-type", "application/json")
                .body(serde_json::json!({ "name": large_name, "n": 21 }).to_string())
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            let j: serde_json::Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
            assert_eq!(j["ok"], true);
            assert_eq!(j["name"], large_name);
            assert_eq!(j["doubled"], 42);
            assert_eq!(j["bodyUsed"], true);

            // C. Binary `Uint8Array` round-trips across inline (128 B), BulkTransfer (4 KiB),
            //    and multi-chunk > 64 KiB (`kind = 6` pull, 96 KiB), plus `arrayBuffer()` subarray.
            for &size in &[128usize, 4096, 96 * 1024] {
                let payload: Vec<u8> = (0..size).map(|i| ((i * 73 + 19) & 0xff) as u8).collect();
                let r = client
                    .post(format!("http://{addr}/bin-bytes?mask=165"))
                    .body(payload.clone())
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), 200);
                assert_eq!(
                    r.headers().get("x-byte-len").unwrap().to_str().unwrap(),
                    size.to_string()
                );
                let got = r.bytes().await.unwrap();
                let expected: Vec<u8> = payload.iter().map(|b| b ^ 165u8).collect();
                assert_eq!(got.as_ref(), expected.as_slice(), "binary mismatch at size {size}");
            }

            let ab_in: Vec<u8> = (0u8..32).collect();
            let r = client
                .post(format!("http://{addr}/bin-ab"))
                .body(ab_in.clone())
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            assert_eq!(r.bytes().await.unwrap().as_ref(), &ab_in[2..30]);

            // D. Non-200 status codes (204, 404, 503, and 500 error).
            let r204 = client
                .get(format!("http://{addr}/status?code=204"))
                .send()
                .await
                .unwrap();
            assert_eq!(r204.status(), 204);
            assert_eq!(r204.headers().get("x-empty").unwrap(), "yes");
            assert!(r204.bytes().await.unwrap().is_empty());

            let r503 = client
                .get(format!("http://{addr}/status?code=503"))
                .send()
                .await
                .unwrap();
            assert_eq!(r503.status(), 503);
            assert_eq!(r503.text().await.unwrap(), "status:503");

            let r404 = client
                .get(format!("http://{addr}/missing-route"))
                .send()
                .await
                .unwrap();
            assert_eq!(r404.status(), 404);
            assert_eq!(r404.text().await.unwrap(), "not-found");

            let r500 = client
                .get(format!("http://{addr}/status?code=500"))
                .send()
                .await
                .unwrap();
            assert_eq!(r500.status(), 500);
            assert!(r500.text().await.unwrap().contains("intentional-500-trap"));

            // E. Async timer Promise + concurrent FSQ2 micro-batching (mixing instant JSON and
            //    deferred `setTimeout` requests so `FSQ2` batch deferral + `b"C"` resume run!).
            let r_timer = client
                .get(format!("http://{addr}/async-timer?ms=5"))
                .send()
                .await
                .unwrap();
            assert_eq!(r_timer.status(), 200);
            assert!(r_timer.text().await.unwrap().starts_with("slept:5#"));

            // Second timer check verifies previous request's losing 5000ms timer was cancelled (`__fsTimerCount` did not accumulate).
            let r_timer2 = client
                .get(format!("http://{addr}/async-timer?ms=2"))
                .send()
                .await
                .unwrap();
            assert_eq!(r_timer2.status(), 200);
            // Inside the handler right after `Promise.race` resolves, only the 1 losing timer is live (cleaned up as the turn exits).
            assert_eq!(r_timer2.headers().get("x-timer-count").unwrap(), "1");

            let mut set = tokio::task::JoinSet::new();
            for i in 0..16usize {
                let c = client.clone();
                set.spawn(async move {
                    if i % 5 == 3 {
                        let resp = c
                            .get(format!("http://{addr}/async-timer?ms=4"))
                            .send()
                            .await
                            .unwrap();
                        assert_eq!(resp.status(), 200);
                        assert!(resp.text().await.unwrap().starts_with("slept:4#"));
                    } else {
                        let resp = c
                            .post(format!("http://{addr}/json"))
                            .body(serde_json::json!({ "name": format!("c{i}"), "n": i }).to_string())
                            .send()
                            .await
                            .unwrap();
                        assert_eq!(resp.status(), 200);
                        let j: serde_json::Value =
                            serde_json::from_str(&resp.text().await.unwrap()).unwrap();
                        assert_eq!(j["doubled"], i * 2);
                    }
                });
            }
            while let Some(joined) = set.join_next().await {
                joined.unwrap();
            }

            // Local, finished ByteBuffer responses can use one bulk transfer
            // without bypassing readers or moving consumption ahead of jobs.
            for (mode, marks) in [
                ("view", "L"),
                ("proxy", "L"),
                ("headers", "HL"),
                ("source", "L"),
                ("queue", "LQQQ"),
                ("prototype", "LRRR"),
                ("shift", "LS65536"),
                ("create", "LCC"),
                ("species", "LSSS"),
                ("promise", "LPPP"),
                ("open", "OL"),
                ("read", "LRRR"),
                ("slice", "LVV"),
                ("cancel", "L"),
            ] {
                let response = client
                    .get(format!("http://{addr}/buffered?mode={mode}"))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.status(), 200);
                assert_eq!(response.headers()["x-snapshot"], "early");
                let body = response.bytes().await.unwrap();
                if mode == "cancel" {
                    assert!(body.is_empty());
                } else {
                    assert_eq!(body.len(), 131_072);
                    assert_eq!(body[0], b'A');
                    assert_eq!(body[131_071], b'Z');
                    assert!(body[1..131_071].iter().all(|&b| b == b'x'));
                }
                let state = client
                    .get(format!("http://{addr}/buffered-state"))
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap();
                assert_eq!(state, format!("{marks}|true|true"), "mode {mode}");
            }

            // Mix exact 1 MiB buffered replies with slightly larger streams.
            // An unknown-size response that follows another frame must resume
            // in a fresh slot. Check both byte routing and exactly-once execution.
            let mut requests = tokio::task::JoinSet::new();
            let gate = std::sync::Arc::new(tokio::sync::Barrier::new(12));
            for i in 0..12 {
                let client = client.clone();
                let gate = gate.clone();
                requests.spawn(async move {
                    let tag = format!("r{i}-");
                    let bulk = i % 2;
                    gate.wait().await;
                    let response = client
                        .get(format!("http://{addr}/pressure?tag={tag}&bulk={bulk}"))
                        .send()
                        .await
                        .unwrap();
                    assert_eq!(response.status(), 200);
                    let call = response.headers()["x-calls"].to_str().unwrap().parse::<u32>().unwrap();
                    let body = response.bytes().await.unwrap();
                    assert_eq!(body.len(), 1_048_576 + if bulk == 0 { tag.len() } else { 0 });
                    assert!(body.starts_with(tag.as_bytes()));
                    assert!(body[tag.len()..].iter().all(|&b| b == b'x'));
                    call
                });
            }
            let mut calls = Vec::new();
            while let Some(result) = requests.join_next().await {
                calls.push(result.unwrap());
            }
            calls.sort_unstable();
            assert_eq!(calls, (1..=12).collect::<Vec<_>>());

            let stats_matrix = srv.shutdown().await.unwrap();
            assert_eq!(stats_matrix.errors, 0);

            // 2. Classic `serve(...)` script with `--epoch-reset` (fixed K=3) on `Variant::Http`.
            let classic_epoch_js = tmp.join("classic_epoch.js");
            fs::write(
                &classic_epoch_js,
                r#"
let epochHits = 0;
serve((req) => {
  epochHits += 1;
  const u = new URL(req.url);
  return Response.json({ hits: epochHits, q: u.searchParams.get("q") || "" });
});
"#,
            )
            .unwrap();

            let epoch_srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: classic_epoch_js,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                whole_program: true,
                epoch_reset: Some(3),
                gc_heap_mib: Some(8),
                cache_dir: Some(cache_dir.clone()),
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting Variant::Http classic serve() with --epoch-reset 3");
            assert!(epoch_srv.variant_http, "classic serve() must use Variant::Http");
            let mut observed_hits = Vec::new();
            for i in 1..=7 {
                let r = client
                    .get(format!("http://{}/?q=r{i}", epoch_srv.address))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), 200);
                let j: serde_json::Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
                assert_eq!(j["q"], format!("r{i}"));
                observed_hits.push(j["hits"].as_u64().unwrap());
            }
            // With `epoch_reset = Some(3)`, requests 1,2,3 see 1,2,3 -> reset -> 1,2,3 -> reset -> 1!
            assert_eq!(observed_hits, vec![1, 2, 3, 1, 2, 3, 1]);
            let epoch_stats = epoch_srv.shutdown().await.unwrap();
            assert_eq!(epoch_stats.errors, 0);
            assert_eq!(epoch_stats.resets, 2);

            // 3. Automatic fallback (`variant_http == false`, `Variant::Script + VM_HTTP_EPILOGUE`)
            //    when an app uses outbound `fetch()` or `ReadableStream` SSE!
            let upstream_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let upstream_addr = upstream_listener.local_addr().unwrap();
            let upstream_task = tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                if let Ok((mut sock, _)) = upstream_listener.accept().await {
                    let mut buf = [0u8; 512];
                    let _ = sock.read(&mut buf).await;
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 13\r\nConnection: close\r\n\r\nupstream-pong",
                        )
                        .await;
                }
            });

            let fallback_mjs = tmp.join("fallback_app.mjs");
            fs::write(
                &fallback_mjs,
                format!(
                    r#"
export default {{
  async fetch(req) {{
    const url = new URL(req.url);
    if (url.pathname === "/proxy") {{
      const up = await fetch("http://{upstream_addr}/hello");
      return new Response("via-fetch:" + (await up.text()));
    }}
    if (url.pathname === "/sse") {{
      const enc = new TextEncoder();
      const stream = new ReadableStream({{
        start(ctrl) {{
          ctrl.enqueue(enc.encode("data: one\n\n"));
          ctrl.enqueue(enc.encode("data: two\n\n"));
          ctrl.close();
        }},
      }});
      return new Response(stream, {{
        headers: {{ "content-type": "text/event-stream" }},
      }});
    }}
    return new Response("fallback-ok");
  }},
}};
"#
                ),
            )
            .unwrap();

            let fb_srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: fallback_mjs,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                whole_program: true,
                cache_dir: Some(cache_dir.clone()),
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting whole-program server with automatic Variant::Script fallback");
            assert_eq!(fb_srv.handler_kind, HandlerKind::Http);
            assert!(
                !fb_srv.variant_http,
                "outbound fetch + ReadableStream must automatically fall back to Variant::Script"
            );

            let rp = client
                .get(format!("http://{}/proxy", fb_srv.address))
                .send()
                .await
                .unwrap();
            assert_eq!(rp.status(), 200);
            assert_eq!(rp.text().await.unwrap(), "via-fetch:upstream-pong");
            let _ = upstream_task.await;

            let rsse = client
                .get(format!("http://{}/sse", fb_srv.address))
                .send()
                .await
                .unwrap();
            assert_eq!(rsse.status(), 200);
            assert_eq!(
                rsse.headers().get("content-type").unwrap(),
                "text/event-stream"
            );
            assert_eq!(rsse.text().await.unwrap(), "data: one\n\ndata: two\n\n");

            let fb_stats = fb_srv.shutdown().await.unwrap();
            assert_eq!(fb_stats.errors, 0);

            // An imported module can require dynamic compilation even if the
            // entry itself is eligible for whole-program HTTP.
            fs::write(tmp.join("dynamic.mjs"), include_str!("../tests/js/eval-finally-completion.js")).unwrap();
            let entry = tmp.join("with-dynamic.mjs");
            fs::write(&entry, r#"
                import "./dynamic.mjs";
                export default { fetch() { return new Response(globalThis.dynamicResult()); } };
            "#).unwrap();
            let dynamic = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: entry,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                whole_program: true,
                cache_dir: Some(cache_dir.clone()),
                ..Default::default()
            }).await.expect("starting linked server for eval in an imported module");
            assert!(!dynamic.variant_http);
            let reply = client.get(format!("http://{}/", dynamic.address)).send().await.unwrap();
            assert_eq!(reply.status(), 200);
            assert_eq!(reply.text().await.unwrap(), "42");
            assert_eq!(dynamic.shutdown().await.unwrap().errors, 0);

            let _ = fs::remove_dir_all(&tmp);
        });
    }

    #[cfg(feature = "http")]
    #[test]
    fn esm_lazy_vmrequest_graph_check_and_split_serve() {
        let cache = shared_test_cache();
        let tmp = cache.dir.join("esm_lazy_vmrequest_tests");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let helper_mjs = tmp.join("helper.mjs");
        fs::write(
            &helper_mjs,
            r#"
export function inspectReq(req) {
  return {
    isReq: req instanceof Request,
    method: req.method,
    tag: req.headers.get("X-Tag"),
    hasTag: req.headers.has("x-tag"),
  };
}
"#,
        )
        .unwrap();

        let app_mjs = tmp.join("app.mjs");
        let app_src = r#"
import { inspectReq } from "./helper.mjs";

export default {
  async fetch(req) {
    const url = new URL(req.url);
    if (url.pathname === "/check") {
      const info = inspectReq(req);
      const body = await req.json();
      const base = new Response(JSON.stringify({ info, sum: body.a + body.b }), {
        headers: { "Content-Type": "application/json" },
      });
      const wrapped = new Response(base.body, base);
      wrapped.headers.set("x-wrapped", "1");
      return wrapped;
    }
    return new Response("esm-fixed");
  }
};
"#;
        fs::write(&app_mjs, app_src).unwrap();
        assert!(
            can_use_lazy_vm_request_for_module_entry(&app_mjs, app_src),
            "clean local ES module graph with instanceof Request must enable lazy VmRequest"
        );

        let reflect_mjs = tmp.join("reflect.mjs");
        let reflect_src = r#"
import { inspectReq } from "./helper.mjs";
export default (req) => new Response(String(Reflect.getPrototypeOf(req) === Request.prototype && inspectReq(req).isReq));
"#;
        fs::write(&reflect_mjs, reflect_src).unwrap();
        assert!(
            !can_use_lazy_vm_request_for_module_entry(&reflect_mjs, reflect_src),
            "Reflect/Request.prototype reflection in local ES module graph must disable lazy VmRequest"
        );

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let srv = serve::VmHttpServer::start(&serve::VmServeOptions {
                input: app_mjs,
                listen: ([127, 0, 0, 1], 0).into(),
                workers: 1,
                cache_dir: Some(cache.dir.clone()),
                queue_capacity: 64,
                ..Default::default()
            })
            .await
            .expect("starting Split L0+L1 ES module lazy VmRequest server");

            let r1 = client
                .get(format!("http://{}/fixed", srv.address))
                .send()
                .await
                .unwrap();
            assert_eq!(r1.status(), 200);
            assert_eq!(r1.text().await.unwrap(), "esm-fixed");

            let r2 = client
                .post(format!("http://{}/check", srv.address))
                .header("x-tag", "  esm-fast  ")
                .body(r#"{"a":19,"b":23}"#)
                .send()
                .await
                .unwrap();
            assert_eq!(r2.status(), 200);
            assert_eq!(r2.headers().get("x-wrapped").unwrap(), "1");
            assert_eq!(r2.headers().get("content-type").unwrap(), "application/json");
            let j: serde_json::Value = serde_json::from_str(&r2.text().await.unwrap()).unwrap();
            assert_eq!(j["info"]["isReq"], true);
            assert_eq!(j["info"]["method"], "POST");
            assert_eq!(j["info"]["tag"], "esm-fast");
            assert_eq!(j["info"]["hasTag"], true);
            assert_eq!(j["sum"], 42);

            let stats = srv.shutdown().await.unwrap();
            assert_eq!(stats.errors, 0);
            let _ = fs::remove_dir_all(&tmp);
        });
    }
}
