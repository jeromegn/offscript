# Module pages for embedders: the loader API (design, 2026-11-11)

Stage 1 of module support (docs/tiered-modules-sizing.md on agent/var-slots).
The goal is the smallest API that lets an embedder run `<script
type="module">` on a page store alongside classic scripts. This note is the
design only; no code has been written yet.

## What the browser embedder already does (Bowser, read-only)

- **Module graphs are prepared on the host, before any engine runs**
  (`page_modules::preload`):
  - the host scans each module's import requests;
  - it resolves every specifier through the import map
    (`ImportMap::resolve(base, specifier)`);
  - it fetches the sources asynchronously on its tokio runtime;
  - JSON modules are keyed `bowser-json:{url}`;
  - quotas apply: 128 sources and `MAX_PAGE_SCRIPT_BYTES`.

  The result is `module_sources: url -> (response URL, text)` plus one notice
  per root whose graph failed, which is reported to the console as an error.
- **Module roots run after the classic scripts, in document order**
  (`ScriptOrder::Module`, deferred). An inline module's key is
  `{base}#bowser-inline-module-{id}`.
- **Engine abstraction.** For each root, the engine is given the source with
  `{"url", "meta", "module": true}`, then a compile turn and an execute turn.
  While running, the engine resolves imports itself against the store's
  `module_sources` and `import_map`.
- **Dynamic `import()`** of something not yet loaded registers an I/O
  request. The host preloads that graph asynchronously, merges its sources
  (`complete_import`), and runs an `ImportCompletion` turn with
  `{"id", "error"?}`. The engine then resumes the import.
- **Module scripts inserted later** (`module_loaded`) go through the same
  preload, then compile and execute.
- **Ferroscript refuses all of this today.** It errors with "Ferroscript
  page scripting does not yet support module scripts", and `allow_dynamic`
  denies `Module`/`ModuleLoad`, because the CLI's loader reads files.

## What Ferroscript has

- **The module algorithms live in the runtime prelude** (`src/modules.js`):
  - Load, Link, Evaluate, async evaluation and cycles;
  - namespaces, `import()` and attributes (json, text);
  - the module map keyed by the host's key, shared by every entry in the
    realm.
- **The prelude asks the host for a module** with
  `__es.module_compile(7 | flags << 8, referrerKey, specifier)`. That is the
  `ModuleLoad` dynamic kind (`src/dynamic.rs`). It currently:
  - resolves paths (`resolve_module`) and reads the file;
  - compiles the unit, natively (`Host::compile_native`);
  - links it into the store and returns the record, or the key of a module
    already compiled.

  This call is synchronous.
- **Entry.** `__es.module_link_entry(key, source)` loads and links, and
  `module_evaluate_entry` and `module_check` evaluate and rethrow. The CLI's
  `run main.mjs` uses these.
- **`import.meta.url`** is a `file:` URL in the CLI and empty in Test262.
- **The documented loader interface** (docs/modules.md, "Loader interface":
  `load(request, referrer, specifier, attributes)` answered by
  `finish(request, unit | error)`) has the right shape. It is not
  implemented: loading is synchronous.

## Proposed API

Three host-facing pieces, in `src/embedding.rs`.

### 1. The host answers module requests: `Host::load_module`

```rust
pub struct ModuleRequest<'a> {
    pub id: u64,              // this request, for a later finish
    pub referrer: &'a str,    // the importing module's key (or the script's)
    pub specifier: &'a str,
    pub kind: ModuleKind,     // JavaScript | Json | Text (import attributes)
}
pub enum ModuleAnswer {
    Ready(ModuleSource),      // answered now
    Pending,                  // answered later by finish_module_load(id, ...)
    Failed(String),           // TypeError(message), as a failed fetch
}
pub struct ModuleSource {
    pub key: String,          // module-map identity: same key, same record
    pub url: String,          // import.meta.url and the base for its imports
    pub source: String,
}
trait Host { fn load_module(&mut self, request: ModuleRequest<'_>) -> ModuleAnswer { Failed("...") } }
```

- **Resolution stays the host's job.** That covers relative URLs, import
  maps, redirects (`url` is the response URL) and the `bowser-json:` keys.
- **The default refuses.** Only the CLI's host keeps today's file
  resolution, so an embedder's realm never reads files. Bowser can then allow
  `Module`/`ModuleLoad`.
- **For a preloaded graph every static import is `Ready` or `Failed`.**
  `Pending` is needed only for what was not preloaded: `import()` of a new
  graph, or a static import the host chose not to preload.

### 2. Running an entry: `run_module_entry`

```rust
pub fn run_module_entry(store, runtime, key, url, source) -> Result<EntryStatus>
pub enum EntryStatus { Evaluated, Threw(String), Async, Waiting }
```

`run_module_entry` loads, links and evaluates the entry, then runs a
microtask checkpoint, as `PAGE_SCRIPT` does for a classic script. Its
status:

- `Evaluated`: the graph settled synchronously and fulfilled.
- `Threw`: a parse, link or evaluation error, or a load that failed. The
  host reports it like a classic script's uncaught exception ("error
  encountered", `PAGE_FAILURES`).
- `Async`: top-level await. The evaluation promise settles in a later turn.
- `Waiting`: a load is `Pending`. The entry continues when the host
  finishes the load.

The outcome of an `Async` or `Waiting` entry reaches the host through
`Host::module_entry_settled(key, Result<(), String>)`, called from the
entry's promise reaction. Several entries share the realm's module map, so a
dependency of two entries is fetched, compiled and evaluated once.

### 3. Finishing a pending load: `finish_module_load`

```rust
pub fn finish_module_load(store, runtime, id, Result<ModuleSource, String>) -> Result<()>
```

The host calls this between turns on the store's thread, from the task its
fetch completion queues (Bowser's `complete_import` / `ImportCompletion`).
It:

1. records the answer;
2. resumes every load waiting on `id` (an entry or an `import()`);
3. runs a microtask checkpoint.

The guest thread never blocks on a fetch: `Pending` returns at once, the
`import()` promise or the entry stays unsettled, and the loop keeps running
other tasks.

### Runtime changes behind it

These belong to the prelude and dynamic code owned by the compiler agent;
they are listed so the work can be sequenced.

- **`ModuleLoad`** asks `Host::load_module`, and answers from a recorded
  finish first, instead of `resolve_module` and the file read. A `Pending`
  answer returns the request id (a number) to the prelude.
- **`__fsModuleLoad` becomes resumable.**
  - A pending request throws a private marker carrying the id.
  - A record is complete once all its requests are loaded.
  - A retry walks the incomplete records from the root. Today a record that
    already left status 0 is skipped even if its own requests are not done.
- **Entry points:**
  - `__es.module_run_entry(key, source)` returns the status above and parks
    `Waiting` entries.
  - `__es.module_resume(id)` retries the parked entries and `import()`s
    waiting on `id`.
  - `__fsModuleImport` parks on the marker instead of rejecting.
- **`import.meta.url`** is the answer's `url`, through a
  `module_set_url(key, url)` table, or a flag saying keys are URLs, with the
  inline-module keys mapped to the document base.

### Behaviour

- **Order.** Classic scripts run first, in order. Module entries are
  deferred: the host calls `run_module_entry` for each, in document order,
  after parsing. An entry with top-level await does not hold up the next
  one, as in HTML: each module script's execution is its evaluation call.
- **Top-level await and cycles.** Unchanged: the prelude's async evaluation
  and cycle handling run as in the CLI.
- **Dynamic `import()`.** It resolves against the importing module's key, or
  a script's key set with `module_set_referrer`. It links and evaluates in a
  reaction, never during the caller's evaluation, as the spec requires.
- **Errors.**
  - A failed fetch is a `TypeError` with the host's message.
  - Parse errors and early errors are `SyntaxError`s.
  - Link errors (an unresolved or ambiguous import) are `SyntaxError`s.
  - Evaluation errors propagate to the entry and to every importer, as the
    spec requires.
- **Unhandled rejections.** Ferroscript does not track unhandled rejections
  in general today. An entry's own failure is reported through its status
  or `module_entry_settled`; anything else is out of scope here.

## Out of scope

- Module workers, and `importScripts`.
- Import attributes other than `type: json` and `type: text`, which already
  exist.
- CSS and Wasm modules.
- `import.meta.resolve`.
- Modulepreload hints (host-side fetching only).
- Caching modules across runs (stage 0, the compiler agent).
- Lazy and tiered module bodies (stage 2): modules stay native, the mode
  they run in today.
- Import maps inside Ferroscript: resolution is the host's.

## What Bowser would change to adopt it

For the user, a description, not a patch.

1. **`page_ferroscript.rs`:**
   - drop the "does not yet support module scripts" refusal and the refusal
     of module packets;
   - allow `Module`/`ModuleLoad` in `allow_dynamic` (the loader no longer
     reads files);
   - implement `Host::load_module`:
     - resolve with the store's `import_map` against the referrer's URL;
     - answer `Ready` from `module_sources` (key = the URL or `bowser-json:`
       key, url = the response URL), `Failed` for a URL whose preload
       failed, and `Pending` otherwise;
     - for `Pending`, start the same preload as a dynamic import does.
2. **Page run** (`page_script.rs`, `ScriptOrder::Module`): for a Ferroscript
   engine, call `run_module_entry(key, url, source)` instead of the
   compile/execute packets, and report `Threw` and `module_entry_settled`
   failures to the console as script errors. `module_loaded` (module scripts
   inserted later) does the same.
3. **`complete_import`:** for a Ferroscript engine, call
   `finish_module_load(id, result)`, with the merged root's source or the
   error, instead of the `ImportCompletion` packet.
4. **Engine policy:** nothing else. Classic scripts keep their tiered path,
   and modules run native until stage 2.
