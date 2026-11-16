# Tiered ES modules: sizing (2026-11-11)

This note sizes what it would take for ES modules to get the start-up path that
classic scripts have. No code was changed for it. Numbers come from this branch's
release CLI (the deferred-bodies round on top of main 521581c6).

## Summary

| | Classic script, `run --tiered` | Module graph, `run main.mjs` |
| --- | --- | --- |
| Top level and functions | Interpreted (tier 0); hot functions tier up | Compiled to native code when loaded, every function |
| Cached across runs | Lazy unit, its native code, deferred bodies, tier-up batches | Nothing: module units are compiled again on every run |
| Browser (Bowser, Ferroscript engines) | Supported | Refused ("does not yet support module scripts") |

Two gaps follow from this table:

- **Modules are never cached across runs.** A warm module run costs about what
  a cold one does. This is the larger gap on repeat visits.
- **Modules never tier.** Every module is compiled to native code up front, so
  none of the start-up work that classic scripts avoid is avoided for modules.

For a browser there is a third gap that is larger than both: its Ferroscript
engines do not run module pages at all.

## 1. What is missing

**How modules run today.**

- `run main.mjs` builds an entry program (`units::compile_module_entry`). It
  calls `__es.module_link_entry(path, source)`, then evaluates the entry.
- The module algorithms are JavaScript, in the runtime prelude `src/modules.js`:
  loading, Link, Evaluate, async evaluation, cycles, ResolveExport and
  namespaces.
- The prelude asks the host for each module through `__es.module_compile`.
  That reaches `DynamicKind::Module` and `ModuleLoad` in `src/dynamic.rs`.
- The host compiles each module with `oxc_module::with_module` and
  `compile_dynamic_unit(..., lazy: None)` (`src/units.rs`, "The loader compiles
  modules eagerly; tier policies apply to scripts, eval and dynamic function
  constructors").
- The resulting unit registers a record and a wrapper: the module body as a
  generator, or an async generator when it has top-level await.
  - Calling the wrapper runs InitializeEnvironment. Its native prologue calls
    `fs_module_environment`, and the runtime then installs the import
    bindings.
  - The wrapper's first `next()` runs ExecuteModule.
- Imported names are `Scope` variables whose value is a `$ModuleImport`.
  `fs_scope_read` follows that value to the exporter's binding on every read,
  which is what makes imports live and gives the exporter's TDZ.

What is missing, by kind:

| Item | Kind | Notes |
| --- | --- | --- |
| `--tiered`/`--lazy` refuse modules (`cli/mod.rs`: "supports one classic JavaScript source script") | Host/loader restriction | Only the CLI check; the lazy path assumes one classic source |
| Module units compiled with `lazy: None` | Policy, one argument | The lazy unit format already describes deferred functions of any script; a module is one more script whose top level is a generator wrapper |
| Module units never reused or cached (`dynamic.rs`: "Modules ... never enter the reuse map"; no disk entry) | Design gap, now small | A module unit may embed one store's layout. Position-independent units (`link_independent_script`) exist now for scripts and tier-up batches, keyed by source digest, options and build |
| Wrapper prologue's `fs_module_environment` hook | Missing bytecode op | Only if the module top level itself is interpreted (stage 3) |
| Reads of imported bindings | Missing op behaviour | The interpreter's static slot and capture-slot sites (`ReadSlot`, `ReadCached`) and native promotion's slot claims read `Scope` slots directly. For a module-scope name they would return the `$ModuleImport` instead of following it. Names that resolve to a module environment must keep the general by-name read (`fs_scope_read`), as direct-eval callers' bindings do, or `ReadSlot` must learn to follow `$ModuleImport` |
| Writes to imports must throw TypeError | Existing behaviour | Binding flags mark imports immutable; the interpreter's general write respects them. Needs a test, not new code |
| Exports seen from other modules | None | Exporters need no change as long as module top-level bindings stay in `Scope` storage. The binding optimizer already forces that for wrappers; the interpreter needs the same rule (a body flag like `dynamic_bindings`) |
| `import()` inside functions | Missing lowering | Native code calls the prelude's `module_import` with the referrer's key (`*referrer*` local). The bytecode compiler needs a call to that intrinsic: small |
| `import.meta` | Mostly present | A read of the `*import.meta*` local, an ordinary binding read once the binding stays in `Scope` |
| Top-level await, async evaluation order | None while the wrapper stays native | The prelude drives the async generator. An interpreted wrapper would use the interpreter's async-generator suspension, which exists for functions |
| Cycles, namespaces, ResolveExport, link errors | None | All in the prelude, engine-independent |
| Deferred functions inside a module | Format: one context bit | Their enclosing scope is the module environment, a dynamic `Scope`. Free names fall to the by-name path, which is correct but slower than slots |

## 2. The embedding API

**Classic scripts.**

- An embedder makes a `LazyScriptSnapshot::independent` (or
  `snapshot_independent_lazy_script_unit`).
- It compiles that to a `LazyScriptUnit` and links it with
  `link_lazy_script_unit`, or, for a page, uses `link_page` with the
  `PAGE_START`, `PAGE_SCRIPT` and `PAGE_LINKED` exports.
- The cache, per script, is: one stem; its `.wasm`, `.lazy-link` (`fslazy2`) and
  native `.cwasm`; the `.tier0-bodies` record; and tier-up batches under the
  program's native digest.

**Modules.** There is no module-graph embedding API. Modules exist only through
the dynamic host hook:

- `Host::allow_dynamic(realm, DynamicKind::Module | ModuleLoad)` must allow them.
- `Host::compile_native` compiles them.
- In the CLI, the runtime reads module files itself (`resolve_module`).
- `compile`/`module_bundle` bundle a graph into one module, whole or linked.

The loader interface in `docs/modules.md` (load(request, referrer, specifier,
attributes) answered by finish(request, unit | error)) is the right shape for
a browser, but nothing outside the CLI implements it.

**In a tiered world**, the embedder would answer each load with a per-module
snapshot, something like `LazyScriptSnapshot::module(key, source)`, compiled
and linked like a classic lazy unit and handed to finish. Each module would
then be its own cache entry: a stem bound to its source and options, a link
record, a deferred-bodies record and tier-up batches. The page path's caching
carries over per module unchanged, because a module is one source with its own
identity. The key is the source digest, not the URL; the URL is only its name
(`set_name`, as in 75958952).

## 3. Bowser today (read-only)

- The default engine is `FerroAuto` (tier 0 first, lazy tier-up).
- Its Ferroscript page path refuses module pages outright:
  - `page_ferroscript.rs`: `ensure!(page.module_roots.is_empty(), "Ferroscript page scripting does not yet support module scripts")`;
  - module packets are refused too ("Ferroscript module scripts are not supported yet");
  - `allow_dynamic` returns false for `Module` and `ModuleLoad` ("CLI module resolution reads files. Never expose it to a web realm").
- Module graphs are preloaded and scanned (`page_modules.rs`, import maps
  included) only for the QuickJS-in-Wasm and SpiderMonkey engines, through
  that engine's own `page_compile` and `page_module_requests`.
- Ferroscript entry points Bowser uses for classic scripts:
  `ScriptSnapshot::independent`, `snapshot_independent_script_unit`,
  `LazyScriptSnapshot::independent`, `snapshot_independent_lazy_script_unit`,
  `compile_script_unit`, `Host::compile_native`, `units::instantiate`,
  `enable_dynamic`, `link_page` and the page exports.
- For modules it uses none.

So a Bowser user on a module page with a Ferroscript engine gets a failed
script preparation, not a slow page. Tiering is the second problem; module
support through an embedding loader is the first.

## 4. Cost of the gap

Both workloads were run three ways:

- the same code as a classic script, native (`run x.js`);
- the same code as a classic script, tiered (`run --tiered x.js`);
- the same code as a one-module graph (`run x.mjs`), which is always native.

The page benchmark does not run as a module: it is sloppy-mode code. A single
module isolates the per-module cost; a graph of several modules pays it once per
module.

"Script-cold" means the runtime is cached but the script is not. Medians of
three script-cold runs and eight warm runs, CPUs 20–23.

| Workload | Mode | Script-cold wall | Script-cold instructions | Warm wall | Warm instructions |
| --- | --- | ---: | ---: | ---: | ---: |
| tooling-acorn-i1 (285 KB parsed) | classic native | 887 ms | 15.4 G | 378 ms | 3.96 G |
| | classic tiered | 636 ms | 11.5 G | 523 ms | 5.34 G |
| | module (native) | 833 ms | 13.6 G | **818 ms** | **11.4 G** |
| app-vdom-i1 | classic native | 250 ms | 4.52 G | 51 ms | 0.63 G |
| | classic tiered | 175 ms | 4.65 G | 68 ms | 0.92 G |
| | module (native) | 191 ms | 4.05 G | **130 ms** | **1.83 G** |

What the table shows:

- **Warm, the gap is caching.** A warm module run is about a cold one minus
  the runtime: acorn-i1 818 ms against 378 ms as a cached classic native
  script and 523 ms tiered; app-vdom-i1 130 ms against 51 and 68.
- **Cold, the gap is tiering.** Script-cold, a module costs what the classic
  native script costs: acorn-i1 833 against 887 ms. Classic tiered is 636 ms
  (−24%) and 175 against 191 ms for app-vdom-i1.

## 5. Staged plan

**Stage 0. Cache module units across runs (1–2 days).**

- Compile each module as a position-independent unit and store its native code
  and link record under a stem bound to its source digest, options and build,
  as independent script units are.
- Link with `link_independent_script`.
- Delivers warm modules at about classic-native warm speed: acorn-i1 from
  818 ms to about 380 ms, app-vdom-i1 from 130 to about 51 ms.
- Low risk: the module record and the prelude are unchanged.

**Stage 1. A module-graph embedding API (3–5 days, in parallel with stage 0).**

- Implement the docs/modules.md loader for embedders: a load hook the host
  answers with a compiled (cached) module unit, and a page entry for
  `<script type="module">` and import maps.
- Delivers module pages in Bowser's Ferroscript engines. Today they fail.
- Mostly API and host work. The runtime side exists.

**Stage 2. Lazy and tiered function bodies inside natively compiled module top levels (1–2 weeks).**

- Pass the lazy policy into `compile_dynamic_unit` for modules. The wrapper
  (InitializeEnvironment, the `fs_module_environment` hook, import
  installation, top-level await) stays native.
- Nested functions become deferred: tier-0 bytecode, the deferred-bodies
  record, tier-up batches.
- Work items:
  - the bytecode compiler and native promotion must read and write names that
    resolve to a module environment through the general `Scope` path (no
    static slot or capture-slot sites for them), so imports stay live and keep
    their TDZ;
  - a lowering for `import()` (the prelude intrinsic with the referrer key) and
    for `import.meta`;
  - a module-context bit in the lazy descriptors;
  - tests for live bindings across tier-up.
- Delivers cold module start-up like classic tiered: acorn-i1 about 833 to
  640 ms, app-vdom-i1 about 191 to 175 ms. Warm runs keep stage 0's cache.

**Stage 3, later and optional. Interpret module top levels (2–3 weeks).**

- A bytecode op for the environment hook.
- Generator and async-generator wrappers in tier 0.
- Hoisted functions instantiated in the prologue, for cycles.
- The top level runs once per page, so the gain is smaller than stages 0–2.

**What could go wrong:**

- **Live bindings and TDZ across modules.** Any cached or slot read of an
  import breaks them silently. Stage 2 must keep those reads dynamic, and
  needs tests across tier-up and promotion.
- **Cycles.** InitializeEnvironment must create hoisted functions before
  evaluation. A native wrapper (stages 0–2) keeps that; stage 3 has to
  reproduce it.
- **Async evaluation order.** The prelude owns it and does not change through
  stage 2.
- **Cache keys.** Key by source digest, never by URL or modification time, as
  for scripts. The URL is only the module's name.

**What I would not do:**

- Bundle modules into classic scripts for tiering. Live bindings, top-level
  await ordering and per-module caching would all be lost or emulated.
- Interpret the module prelude.

## Recommendation

Do stage 0 and stage 1 first.

- Stage 0 is the largest repeat-visit win: about 440 ms on acorn-i1 and 80 ms
  on app-vdom-i1, per warm visit.
- Stage 1 turns module pages in the browser from failing to working.

Stage 2 follows, for cold start-up (24% on acorn-i1). Stage 3 waits for
evidence that module top levels matter.
