# Module pages for embedders (2026-11-11)

Stage 1 of module support (docs/tiered-modules-sizing.md on agent/var-slots).
The first version of this note proposed a three-call API. It was written
against a stale Bowser checkout. Bowser's master (33d392d, "Run module
scripts on Ferroscript through the runtime's module records") already runs
module pages on Ferroscript, so this revision describes how it does that and
reduces the proposal to the gaps it works around. No code has been written.

## How Bowser runs module scripts on Ferroscript (33d392d)

- **Host hooks.**
  - `Host::allow_dynamic` admits `DynamicKind::Module` and still refuses
    `ModuleLoad`, the runtime's file loader.
  - Each module is compiled through the dynamic host hook, natively
    (`Host::compile_native`, in Bowser's compiler process).
  - `dynamic_disk_cache()` is false.
- **Runtime entry points.** All of them are on the private `__es` object, and
  the page adapter (`page_ferroscript.rs`, BOOTSTRAP) captures them before
  author code runs:
  - `module_set_compile` replaces the prelude's HostLoadImportedModule with
    the adapter's loader. The loader keeps the original compile function and
    calls it with kind 6 (`Module`) and the key and text.
  - `module_map`, `module_native(3, env, slot)` and `module_register`, which
    is wrapped to set `import.meta.url`.
  - `module_import`, which is wrapped for `import()`, and
    `module_set_referrer('')`.
  - `promise_new`, `_resolve`, `_reject`, `_state`, `_result` and
    `_await_callbacks`.
- **Sources.** The host preloads every static graph, as it does for the other
  engines. It discovers imports with the QuickJS scanner (now for every
  engine), resolves them through the import map and fetches them
  asynchronously, keeping `module_sources` by resolved key. The loader is
  synchronous:
  1. It resolves through the bridge (`moduleResolve`).
  2. It returns the key if the realm already has the record.
  3. Otherwise it reads the preloaded text through the JSON I/O bridge in
     pieces of `MAX_MESSAGE / 2` (`moduleSource`, JSON-escaped), joins them
     into a JS string, and compiles that.

  JSON modules are compiled as `export default __es.module_parse(text)`.
- **Ordering.** Classic scripts run first. Module roots are deferred
  (`ScriptOrder::Module`): the packet carries only the root's key
  (`Pending::Module`), and a `page_event` `{"moduleEntry": key}` calls
  `modules.run(key)`. That calls the runtime's `module_import(undefined,
  key)`, with a `root` variable so the first compile call uses the root's
  key. Loading and linking happen in that turn, and evaluation at the
  following microtask checkpoint. Entries share the realm's module map.
- **`import()`.** The wrapper asks the host (`moduleQueue`):
  - if the module is preloaded, it calls the runtime's import directly;
  - otherwise the host fetches the module's graph, `complete_import` runs a
    `{"moduleLoaded": …}` event, and the continuation resolves the promise
    with the runtime's import, or rejects it with a TypeError.

  The pending and resume step lives in the adapter, around a synchronous
  runtime.
- **Top-level await and cycles.** The prelude handles them.
- **Errors.** A synchronous throw from an entry is reported with
  `__bowserReport('exception')`, and the entry returns -1. A later rejection
  is reported from a promise reaction. A fetch failure is a preload notice
  (static) or a TypeError (`import()`).
- **`import.meta.url`.** The response URL, written into the module
  environment's `import.meta` slot through `module_native(3, record.env,
  fields.m).url` as the record registers.
- **Security.** Ferroscript's native I/O bridge is reachable from author
  code, so Bowser issues each realm one loader token and serves `module*`
  and `workerImport*` operations only inside requests that carry it. The
  adapter also captures `JSON.parse` and `JSON.stringify`.
- **Test.** `ferroscript_module_scripts_link_await_import_dynamically_and_keep_loader_operations_private`
  covers a static graph with a live binding, JSON, top-level await,
  `import.meta.url`, `import()` from a module and from a classic script, and
  loader privacy. No module test is ignored.

## What it works around, or leaves unsupported

1. **It depends on private runtime internals.** The `__es` names, compile
   kinds 6 and 7, the flags in `kind >> 8`, the register JSON's `m` field,
   `module_native(3, …)`, and the `root` hack that injects an entry key
   through `module_import`. A prelude refactor would break Bowser without a
   compile error. Its docs already warn of the same for `fs_realm_create`.
2. **Every module's source is copied several times.** Host `String` → JSON
   escape per piece → JS strings → join → the compile hook's UTF-16 to UTF-8
   decode → the frontend.
3. **The loader-token machinery exists only because module sources flow
   through a bridge author code can reach.**
4. **Graph discovery runs QuickJS's scanner** (another engine's Wasm module
   and parser) on every module of a Ferroscript page.
5. **Unsupported:**
   - text modules (`type > 1`: "Unsupported module request");
   - module workers (the loader exists only in the document realm);
   - a static import outside the preloaded graphs ("Module was not
     preloaded"; only `import()` has the queue path).
6. **Speed.** Modules compile synchronously on the page thread, natively,
   with no frontend worker, no tier 0 and no cache. Bowser's own docs say so.

## What is still worth building

The three-call proposal (`run_module_entry`, `finish_module_load` and a
pending answer) is not needed and is dropped. The pending and resume step
works in the adapter because the host fetches before it calls the runtime.
What remains are the gaps above, in order of value:

1. **A published, synchronous loader hook in Rust**, in place of
   `module_set_compile` and the bridge:

   ```
   Host::load_module(referrer, specifier, kind) -> Ready { key, url, source } | Failed(message)
   ```

   `ModuleLoad` would ask it, instead of reading files, when the host
   implements it.
   - The source goes from the host to the compiler with no JSON, no JS
     string and no bridge, so gaps 2 and 3 disappear.
   - `url` becomes `import.meta.url`.
   - Bowser no longer depends on the prelude's internals for loading (gap 1).
   - It is the natural place for stage 0's cache lookup (below).

   Bowser's adapter would keep only its entry and `import()` queue.
2. **A small entry call**, for example `embedding::import_module(store,
   runtime, key)` returning the evaluation promise's state. It replaces the
   `root` hack and the private promise intrinsics.
3. **Optional: `ferroscript::module_requests(source)`** (the oxc parser's
   import requests with their attributes), so a Ferroscript page's graph
   discovery does not instantiate QuickJS (gap 4).

Out of scope as before: module workers, text and CSS modules in Bowser,
`import.meta.resolve`, unhandled-rejection tracking, and tiered module
bodies (stage 2).

## Stage 0 (the compiler agent's module unit cache) and Bowser

The text Bowser hands the compiler is the same on every visit: the fetched
source, reassembled byte for byte, with the response URL as key. JSON
modules are synthesized deterministically. A cache keyed by source digest
would therefore see the same text and key. As it stands, though, Bowser
would not benefit:

- **Bowser's `Host::dynamic_disk_cache()` returns false.** That setting
  exists to keep origin-specific eval code off disk. If stage 0's entries
  honor it, Bowser's modules are never cached across processes. Modules are
  fetched resources, like the classic scripts Bowser already caches, so this
  needs an embedding-side policy of its own, for example a separate
  `Host::module_cache()`, or caching module units through the independent
  script cache.
- **A module unit embeds its key** (the register record's `k`). The cache
  must key by text and key, or make the key a link-time import. That is
  fine for Bowser (same URL each visit), but the same file under two URLs
  would not share an entry.
- **Bowser compiles natively in an isolated process** (`compile_native`), so
  the lookup has to happen before that call, in the dynamic-unit path that
  kind 6 reaches, not only in the CLI's `ModuleLoad` file path.
- **With loader hook 1** the cache can key on the host's answer (key, url,
  source digest) instead of the reassembled JS string.

## Bowser's WebAssembly API and external buffers (246f101)

Bowser runs page Wasm modules in the page's store:

- `WebAssembly.Memory.buffer` is an `ArrayBuffer` over the module's memory
  (`embedding::ExternalMemory`). Bowser makes the accessors once per memory
  and caches them (`memories[at].accessors`).
- Growth detaches the buffer (`detach_external_buffer` in `detach_grown`),
  and the next read makes a new one.
- Nothing is copied when control crosses into or out of the module.

The three review notes, applied to this usage:

- **Accessors stored as funcrefs in a GC struct: yes, every element access
  pays a libcall.** The compiled `fs_external_load` (runtime at main
  2650c7ce) reads `storage.load` with `call wasmtime_builtin_get_interned_func_ref`,
  then `call *%r8`. The struct field holds an interned funcref id, and this
  Wasmtime resolves it through the store's func-ref table on every read
  (`func_environ/gc.rs`, `read_field_at_addr`). So an element access to a
  `WebAssembly.Memory` view costs the general storage helper, a Rust
  builtin call and an indirect call. Any typed-array loop over Wasm memory
  pays it on every element; that is common in Emscripten and wasm-bindgen
  glue. Holding the accessors where Wasm reads a plain `VMFuncRef` would
  remove it: a runtime funcref table, with an i32 slot in `ExternalBytes`,
  read by `call_indirect`.
- **Whole-memory copies in `toBase64`, `toHex`, `setFromBase64` and
  `setFromHex`: applies in principle.** `fs_buffer_bytes` copies the whole
  external buffer, which is the whole memory, even for a small view, and the
  `setFrom*` methods commit it back. Page code rarely calls these (ES2026)
  on Wasm memory, but a loop encoding small chunks of a large memory is
  O(memory) per call.
- **The per-engine accessor-module cache never drops an engine: does not
  apply to Bowser.** It has one process-wide Ferroscript engine
  (`wasm_compiler::ferro_engine`, a `OnceLock`), so the cache holds one
  entry. It matters only to processes that create many engines (tests).
  Bounding it as `engines::MODULES` does (4 engines) would cover that.

## Built: the loader hook and the entry call

Items 1 and 2 above are implemented. Item 3 (`module_requests`) is not.
Stage 0's module cache sits behind the hook: the answer's `source` goes to
`dynamic::module_unit`, the record registers under the answer's `key`, and
the unit is cached by its text unless `Host::module_cache()` answers false.

### The API (`ferroscript::embedding`)

```rust
pub enum ModuleKind { JavaScript, Json, Text } // ordinary (JS or Wasm), JSON, text
pub enum ModuleAnswer {
    Ready { key: String, url: String, source: String },
    Wasm { key: String, url: String, bytes: std::sync::Arc<[u8]> },
    Failed(String),
}

trait Host {
    // HostLoadImportedModule, synchronous. Default: Failed("this host loads no modules").
    fn load_module(&mut self, realm: RealmId, referrer: &str, specifier: &str, kind: ModuleKind) -> ModuleAnswer;
}

// Wasm answers are selected by the host response MIME type, not the URL.
// See docs/wasm-esm.md for phases, CSP and resource bounds.
pub enum ModuleEntry { Evaluated, Pending, Threw(String) }
pub fn import_module(store, runtime: Instance, specifier: &str) -> Result<ModuleEntry>;
pub fn settled_module_entries(store, runtime: Instance) -> Result<Vec<(String, Result<(), String>)>>;
```

- **`load_module`.** The runtime asks it for every module request, static or
  `import()`, when `allow_dynamic(realm, DynamicKind::ModuleLoad)` allows it.
  - `referrer` is the importing module's key, or the script referrer for a
    script's `import()` and for entries (`""` unless the host set one).
  - The host resolves (relative URLs, import maps, redirects) and answers
    `Ready` with:
    - `key`: the record's identity in the realm's module map, so the same
      key always gets the same record, compiled once;
    - `url`: `import.meta.url`;
    - `source`: the text.
  - For `Json` the runtime checks the text and makes a module whose default
    export is the parsed value; for `Text`, one whose default export is the
    string.
  - `Failed(message)` rejects the import, or fails the entry, with a
    TypeError carrying the message.
  - The CLI's host implements it with its file loader (relative and
    absolute paths, `file:` URLs, `json:`/`text:` keys). It answers an empty
    `url`, so `import.meta.url` stays the prelude's `file:` URL.
- **`import_module`** runs a module script, as HTML's "run a module
  script" does:
  - It asks `load_module(script referrer, specifier)` for the entry, loads
    and links the graph, evaluates it now, then runs a microtask checkpoint.
  - It returns `Evaluated` (the evaluation fulfilled), `Pending` (top-level
    await not finished), or `Threw` with `String(error)` for a load, link
    or evaluation error.
  - Entries share the realm's module map, so a dependency of several entries
    is fetched, compiled and evaluated once.
  - Importing an entry that already ran gives its result again without
    running it.
- **`settled_module_entries`** reports the pending entries whose evaluation
  has since settled, as `(specifier, Ok | Err(text))`, in settling order.
  Call it after each turn; it does nothing when no entry is pending.

Behind them:
- `ModuleLoad` (src/dynamic.rs, the `DynamicKind::ModuleLoad` arm of
  `compile`) asks the host instead of reading files. A failure comes back as
  a string that names no record, and the prelude throws it as a TypeError
  (`__fsModuleLoaded`, src/modules.js).
- The prelude asks for a module's url when it creates its `import.meta`.
  `__fsModuleMeta` makes a flag-8 `ModuleLoad` request through the host's
  own compile entry, which a replaced loader does not intercept.
- The entry operations are `__es.module_host` in the prelude, reached
  through the runtime export `fs_module_host` (`embedding::install_module_host`).

### What the browser would change

For the user, a description, not a patch to Bowser.

**Delete:**
- From the adapter (`page_ferroscript.rs` BOOTSTRAP):
  - the module loader that replaces the runtime's compile hook
    (`es.module_set_compile`);
  - its captures of `__es`: `module_map`, `module_native`, `module_register`
    and the `import.meta.url` patch through `module_native(3, …)`,
    `module_import`, `module_set_referrer`, and the `promise_*` intrinsics;
  - the `root` variable that injects an entry's key into the first compile
    call;
  - `modules.run`.
- From the host I/O bridge: the `moduleSource` operation (sources sent to
  JavaScript in JSON-escaped pieces, `bridge_text_end`) and `moduleResolve`.
- The loader token as far as modules go. Only `workerImport*`, if workers
  keep that path, still needs it.
- In `page_script.rs`, `Pending::Module` and the `{"moduleEntry": key}`
  event.

**Call instead:**
1. **`allow_dynamic`:** allow `ModuleLoad`. The runtime no longer reads files
   for it; it asks the host.
2. **`Host::load_module`:**
   - resolve `specifier` against the referrer's URL with the store's
     `import_map`;
   - answer `Ready` from `module_sources`: the resolved URL (or the
     `bowser-json:` key for a JSON request) as `key`, the response URL as
     `url`, and the text as `source`;
   - answer `Failed` with the preload notice for a URL whose preload failed,
     or for one not preloaded.
3. **Module roots:** for each, in `ScriptOrder::Module` order, after the
   classic scripts, call `embedding::import_module(store, runtime, key)`.
   - The host answers `load_module("", key)` with the root itself. An inline
     module's key is its `#bowser-inline-module-N` key, with the document
     base URL as `url`.
   - Report `Threw` as a script error, as `__bowserReport('exception')` does
     today.
4. **After each turn:** call `settled_module_entries` and report the `Err`
   ones.
5. **`import()` of a graph that is not preloaded:** keep the adapter's
   `import()` wrapper and its `moduleQueue` request. Once `complete_import`
   has merged the graph's sources, call the captured `module_import` again;
   the hook now answers `Ready`. This wrapper, and its capture of
   `__es.module_import`, is the one private capture left. The loader is
   synchronous by design (the pending and resume step was dropped), so a
   module that is still not preloaded fails with the host's message.
6. **Disk caching:** answer `Host::module_cache()` false where module units
   must not reach disk (private browsing). Compiled module units are
   otherwise cached by their text.

Tests (library, `src/embedding/module_host_tests.rs`), with a host that
answers from an in-memory graph by URL:
- `module_scripts_run_through_the_hosts_loader`: a classic script and module
  entries with a static import, a JSON module, a cycle, `import.meta.url`
  from the answer, a dynamic import of a preloaded module, top-level await
  that a later classic script releases (`Pending`, then
  `settled_module_entries`), a failed load (TypeError with the host's
  message), a module that throws (run once, its error kept), a rejection
  after an await, and two entries sharing a dependency that runs once.
- `module_cache_opt_out_keeps_no_unit`: a host answering false from
  `module_cache` compiles the module in each store and leaves no reused or
  stored unit for its text; one answering true leaves both.

### The browser's current adapter keeps working

Bowser's adapter from before these calls (33d392d) uses the private `__es`
entries. `legacy_adapter_modules_keep_working` plays it as closely as a
script can:
- a replaced compile hook over a preloaded source map, compiling with kind 6;
- `ModuleLoad` refused by the host;
- the `import.meta.url` poke through `module_native(3, record.env, fields.m)`
  from a wrapped `module_register`;
- an entry through `module_import` with the `root` workaround, with a
  static import, a dynamic import and `import.meta.url`.

It runs with the module cache on and off. Two things had broken it:

- **Stage 0's key-less units (1371cbcd, "Cache module units by their text
  across runs").** A cached unit's record writes binding keys as names, and
  the prelude resolves them (native 5). The adapter parses the record's
  fields itself and passed the name `*import.meta*` to native 3, which read
  it as a number (key 0). The module then failed with `ReferenceError:
  undefined`. Native 3 now takes a binding's name as well as its key.
  Verified: the test passes at 1371cbcd^ (d018d87b), fails at 1371cbcd and
  at main 8842cb09, and passes with the fix.
- **This change's url query.** `__fsModuleMeta` asks the host for the url
  with a `ModuleLoad` request. A host that refuses `ModuleLoad` threw a
  TypeError into registration. The query now treats a refusal as no url,
  and the adapter's own poke sets it.

Unchanged for that adapter:
- its replaced loader is still called for every request, with the same
  arguments (kind `7 | flags << 8`, the referrer key, the specifier);
- kind 6 still compiles a module and returns its record;
- a string it returns is still looked up in the module map (`__fsModuleLoaded`
  throws a TypeError only for a string that names no record, where the old
  code failed on `undefined`);
- `module_register` and `module_import` keep their arguments and record
  shape (`key`, `env` and the other fields).
