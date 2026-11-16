# ECMAScript modules

Status: design for the `agent/modules` lane, built on separately compiled
units (`docs/runtime-split.md`). Scripts that use no module syntax keep
byte-identical whole-module output.

## Goal

Source Text Module Records with the specification's semantics, for three
hosts that differ only in how they find and compile source:

- **Browser.** The compiler runs in the page. `<script type=module>`, import
  maps and `import()` fetch module source over the network, compile it on
  demand and link it into the running store.
- **CLI.** `run` loads a module graph from the file system; `compile` emits
  one whole module for a graph that is known at compile time.
- **Test262.** Module tests (`flags: [module]`) and scripts calling
  `import()` resolve specifiers relative to the test file and its
  `_FIXTURE` files.

In scope: module records, linking with live bindings across units, cyclic
graphs and the evaluation order of ES2024 16.2.1.5.2–16.2.1.5.3, top-level
await (async module evaluation, 16.2.1.5.3.2–16.2.1.5.3.4), `import()`,
`import.meta`, module namespace objects, and JSON modules if the parser work
is small. Host-declared Wasm modules and both source-import forms now use this
loader; see [Wasm ESM phases, policy and bounds](wasm-esm.md). Out of scope:
`import defer`, `ShadowRealm`, module blocks.

Test262: 832 test files carry the `module` flag and are harness-blocked
("module realm/loader adapter not implemented"); with the scripts that call
`import()` (`language/expressions/dynamic-import`, 1,005 files) and
`import.meta`, about 2,200 variants are in reach.

## Where the algorithms live

The module algorithms are ordinary JavaScript over promises, records and
callbacks, so they live in a runtime prelude (`src/modules.js`, lowered into
the runtime unit R only, like the async generator driver): LoadRequestedModules,
Link and InnerModuleLinking, Evaluate and InnerModuleEvaluation,
ExecuteAsyncModule, GatherAvailableAncestors, AsyncModuleExecutionFulfilled
and Rejected, ResolveExport, GetModuleNamespace and the dynamic-import
continuation. Writing them once in the runtime makes every host run the same
code; hosts only implement the loader below. Whole modules that use no module
syntax do not contain the prelude. The prelude runs inside one function, so
none of its names are properties of globalThis (`tests/js/prelude_globals.js`
checks this for R, which `run` links every script against). Its entry points
(`module_register`, `module_import`, `module_link_entry`, ...) and the natives
it compiles and binds through (`module_compile`, `module_native`) are
properties of the private `__es` object, which adds no global name; the
`Function` constructors' helper (`src/dynamic.js`) lives there too.

A module record is a prelude object holding the static fields the compiler
computed (requested modules with attributes, import entries, local, indirect
and star export entries, whether the body contains top-level await) and the
dynamic ones the algorithms keep ([[Status]], [[DFSIndex]],
[[DFSAncestorIndex]], [[CycleRoot]], [[AsyncEvaluation]] order,
[[PendingAsyncDependencies]], [[AsyncParentModules]], [[EvaluationError]],
[[TopLevelCapability]], [[Environment]], [[Namespace]], the loaded-modules
map). The module map of the realm is a `Map` keyed by the host's resolved key
for (referrer, specifier, attributes).

## Compiling a module

A module is parsed with `parse_module` (strict, `await` reserved at top
level, early errors for duplicate exports and unresolvable local exports).
Its import and export entries come from the parser (`import_entries`,
`export_entries`, `requests`). The unit's top-level code does not run the
body; it calls the runtime's `__es.module_register` with the static record
fields (constant data) and a *wrapper*: the module body as the body of a
generator function, or of an async generator function when it contains
top-level await. That reuses the function machinery for the module
environment:

- *InitializeEnvironment* is calling the wrapper. FunctionDeclarationInstantiation
  creates the environment (a `Scope` whose parent is the global scope),
  every var binding, every let, const and class binding in TDZ, and the
  hoisted functions, and a generator call stops there without running the
  body. The translator emits a hook at the end of that prologue that hands
  the environment to the runtime, which then adds the import bindings.
- *ExecuteModule* is the first `next()`: the body runs to completion (a
  synchronous module never yields). For an async wrapper `next()` returns a
  promise, which settles the capability of ExecuteAsyncModule; `await`
  inside it is the existing async generator `await`.

Rewrites before lowering: import declarations disappear (their bindings are
the runtime's); `export` before a declaration or `var` statement is
dropped; `export default` of a hoisted declaration keeps the declaration
(an anonymous one is named "default"); `export default expression` becomes
`const *default* = expression` with NamedEvaluation of "default"; export
lists and re-exports have no code. The wrapper has no `arguments` object
(module code that mentions `arguments` resolves it in the global scope), `this` is undefined, and
module code is strict.

Generators normally instantiate their hoisted functions in the body; the
hoisting pass keeps a module wrapper's before the marker that starts the body,
so they exist once the wrapper returns, as InitializeEnvironment requires for
cycles. The translator emits the hook (`fs_module_environment`) in the same
prologue, and the binding optimizer treats a wrapper like a direct eval
caller: its bindings stay in `Scope` storage.

## Live bindings

Imported names are declared by the wrapper as `var`s, so the translator and
the binding optimizer see them as the module's own; the runtime then replaces
each slot's value with a `$ModuleImport` (the exporter's environment and the
binding's key) and marks the binding immutable. `fs_scope_read`, through
which every scope read goes, follows such a value to the exporter's binding
on every read (the runtime unit wraps it; whole modules keep the original),
so later assignments in the exporter are visible and reads before its
initialization throw the target's ReferenceError. Writes to an import throw
a TypeError, as for any immutable binding. Exporters need no change.

`import * as ns` binds `ns` directly to the namespace object (an ordinary
immutable binding). `export * as ns from` exports a namespace, and so does
`export { ns }` of a namespace import: ParseModule turns it into the same
indirect entry, so two modules that re-export one namespace this way agree
under `export *` instead of being ambiguous. Re-exports resolve through
ResolveExport at link time, so an indirect entry always points at the module
that owns the binding.

The binding optimizer must keep every top-level binding of a module, and
every name a module imports, in `Scope` storage: the importer reaches
exported bindings by name through another module's environment, and imported
names must not be cached in locals. Functions nested in modules keep their
optimizations for their own bindings.

## Namespace objects

A module namespace exotic object has a sorted, fixed export list, a null
prototype, `@@toStringTag` "Module", and internal methods that read bindings
live, refuse writes and deletions and never extend. It is implemented as a
proxy whose handler the prelude owns and never exposes, over a non-extensible
null-prototype target that has every export as a writable, enumerable,
non-configurable data property: the proxy machinery already implements every
internal method and checks the invariants, and the traps implement 10.4.6.
A namespace is created once per module, lazily (GetModuleNamespace). Each
`ns.name` goes through the `get` trap; resolving a statically known export of
a namespace import to a direct binding read is a later optimization.

## Top-level await

A module with top-level await, or one that depends on one, evaluates
asynchronously as the specification describes: `execute` returns after its
first `await`, and the prelude's AsyncModuleExecutionFulfilled and Rejected
continue the graph in [[AsyncEvaluation]] order; a rejected module rejects
its own capability before its async parents'. Evaluate returns a promise;
the host's entry point waits for it. Synchronous graphs settle their
promise before Evaluate returns. A module whose evaluation threw has no
cycle root, so a later Evaluate of it rejects with the same error.

## Loader interface

(Built for embedders as `Host::load_module`, synchronous, with
`embedding::import_module` for module scripts: docs/module-embedding.md.
The description below is the original asynchronous design.)

The runtime asks the host for modules through one asynchronous hook and the
host answers through one export, so a browser can fetch and compile without
blocking and the CLI and Test262 can answer immediately:

```
runtime -> host   load(request, referrer, specifier, attributes)
host -> runtime   finish(request, unit | error)
```

`referrer` is the importing record's host key (or the script's, for
`import()` in a script), and `request` identifies the pending
HostLoadImportedModule call. The host resolves the specifier (relative URLs,
import maps, file paths), finds or compiles the unit, links it into the store
and calls `finish` with the record the unit registered, or with an error that
becomes the spec's rejection reason (a TypeError for a failed fetch, the
SyntaxError of a parse or early error). FinishLoadingImportedModule keeps the
result in the referrer's loaded-modules map, so the same request always gets
the same record.

The hook is asynchronous by design: in the browser, `load` starts a fetch
and returns; `finish` comes from a later task, after the source has been
compiled in the page. The CLI and Test262 hosts are simpler loaders that
call `finish` before `load` returns. Static imports of modules that are not
loaded yet and `import()` go through the same path, so compiling on demand
is the normal case, not a special one.

The host owns fetching and the unit cache. A cache entry is keyed by the
resolved URL or path, a hash of the source, the compiler configuration and
the runtime build, so it is valid for every store that shares that runtime.
Reusing a compiled unit across stores needs units that do not embed one
store's layout (next section); until then the cache holds source and parse
results, and each store compiles its own units. Errors are the
specification's rejection reasons: the loader turns a missing file or a
failed fetch into a TypeError, a parse or early error into the SyntaxError
the parser reports, and the runtime raises link errors (an unresolvable or
ambiguous import) as SyntaxErrors itself.

Hosts:

- **Test262** resolves `./name` against the test file's directory, reads
  `_FIXTURE` files, and fails anything else. The harness runs as a script
  first in the same realm; the test then loads as the entry module, or, for
  scripts, runs as before and resolves `import()` the same way.
- **CLI `run`** resolves relative specifiers against the referrer's path and
  bare specifiers as an error (no package resolution yet).
- **CLI `compile`** bundles statically, with a loader table built at compile
  time; see "CLI module graphs (plan)".
- **Browser** fetches, applies the import map, compiles in the page and
  caches by URL.

## CLI module graphs (plan)

Today every CLI input goes through the TypeScript bundler
(`src/modules.rs`): TypeScript 7 checks the graph and emits CommonJS-style
JavaScript that is compiled as one script. That keeps TypeScript's type
checking, but it is not module semantics: it rejects namespace imports and
re-exports, top-level await, `import()` and `import.meta`, and its emitted
bindings are not the specification's (no TDZ for imports, its own
evaluation order). The plan replaces it for JavaScript with the native
records above, in two forms, and later lets TypeScript use them too.

**Which path.** An input is a module when it is `.mjs` or `--module` is
given. A `.js` file with `import` declarations keeps the bundler, which
existing programs rely on, until the native path covers what the bundler
does; then a `.js` input that parses only as a module can switch. Scripts
and TypeScript keep today's path, byte for byte.

**`run`: linked units (implemented).** A `.mjs` input, or any JavaScript
input with `--module`, is a module; `run` compiles a program unit that is only

```
__es.module_link_entry(path, source); __es.module_evaluate_entry(); __fsDrain(); __es.module_check();
```

against the cached script runtime, as the Test262 executor does, and the
host's dynamic compiler loads every other module on demand. Resolution:
`./`, `../` and absolute paths against the referrer's directory, `file:`
URLs, and nothing else (bare specifiers are a TypeError until package
resolution exists; Node-style resolution with `package.json` `exports` is a
separate decision). Keys are canonical paths, so a file reached through two
specifiers is one module; `import.meta.url` is its `file:` URL. The JSON and
text attributes work as in Test262. An uncaught exception or a rejected
evaluation exits with status 1 and prints the error, like a script.
Startup costs about 5 ms of compilation per module beyond the cached
runtime; there is no whole-module compile. The parser's error for a
dependency is printed with its path, since the SyntaxError the program
sees carries no location. Until bundling exists, `compile` of a module is
an error.

**`compile`: static bundling into one whole module (implemented,
`src/module_bundle.rs`).** A whole module has no compiler, so its graph must
be known at compile time:

1. Walk the graph from the entry: static imports and re-exports, plus
   `import()` calls whose specifier is a string literal, with their
   attributes. Read, parse and check every module; any parse error, early
   error or missing file is a compile error naming the file.
2. Lower each module with the same lowering as a unit (`module_units`), into
   one program: the prelude parts the graph needs (records, namespaces,
   `import()`, async evaluation only with top-level await), then every
   module's registration, then the entry's link and evaluation, then the
   drain. Registration only creates environments and hoisted functions, so
   registering all modules first is unobservable.
3. Replace the host loader with a table built at compile time: (referrer
   key, specifier, type) to module key. The bundle installs a lookup in it
   as the prelude's compiler (`__es.module_set_compile`), so `import()` of a bundled module behaves as in
   `run`, and any other specifier rejects with a TypeError ("module not
   bundled").
4. Keys are paths relative to the entry's directory, so the loader does
   not depend on where the artifact runs; the table covers every static and
   literal edge exactly, and a computed `import()` resolves its relative
   specifier lexically against the referrer's key. `import.meta.url` is the
   `file:` URL of the module's compile-time location (an embedder-supplied
   base is a later option).

As built, the bundle carries only the prelude parts the graph needs (core
records and linking; `import.meta`; namespaces for namespace imports,
`export * as` and `import()`; async evaluation with top-level await; and
`import()`), plus the module natives. RegExp and normalizer linking is
decided by analyzing the modules themselves (the support code is trusted).
A one-module graph that prints compiles to 1,486,379 bytes against 1,446,545
for the same script (+2.8%); the async generator driver comes only with
top-level await or async iteration. `run --link whole` runs a bundle.

The runtime support whole modules need is the prelude, the `$ModuleImport`
read in `fs_scope_read` and the module natives. They are added only when the
program contains a module, so programs without modules keep byte-identical
output; the cost for programs with modules is measured (expected: the
prelude's code, one type and a type test on scope reads in that program).
`compile --link runtime` (implemented) instead emits a program unit with
every graph source embedded as a string and the same table, whose loader
hands each source to the linked runtime's compiler when the module is
first loaded; embedded modules keep their relative keys. A three-file
graph (two modules and a JSON file) is 24 KB this way, and runs without
its sources.

**TypeScript (implemented for the script runtime).** `.ts --mode js` and
`.js` graphs with imports keep TypeScript 7's loading and checking
(`src/modules.rs`: the same file graph, specifier rewriting, diagnostics and
front-end restrictions), but the CLI now has it emit ES modules (`module:
esnext`) instead of CommonJS (`modules::bundle_native`), and compiles the
emitted modules on the native records: one whole module through
`module_bundle::compile_graph`, or a linked unit with `--link runtime` (the
default of `run`). Keys are paths relative to the entry's directory, which
also give `import.meta.url` (the checker sees `interface ImportMeta { url:
string }`); the table holds exactly the emitted import, re-export and
string-literal `import()` edges, so type-only imports stay erased. Other
`import()` specifiers resolve lexically at run time among the graph's
modules. The ES-module emission accepts what the module records support:
runtime cycles (the graph is every module the entry reaches; the records
order evaluation), namespace imports and re-exports, top-level await,
`import()` and `import.meta`; the front end still rejects import attributes,
`import()` type queries, namespace declarations and the CommonJS forms. The
CommonJS `bundle_file` remains for the HTTP runtime, with its restrictions,
and as the reference the emission is tested against: a library test runs
graphs both ways and requires the same acceptance, rejections and output,
except for the forms only the records support, which the CommonJS bundle
must reject and the records must run. `tests/modules.rs` runs every graph on
the records and, where the CommonJS bundle accepts it, compares the two.
Scripts without imports or exports keep the script path, byte for byte, and
cannot call `import()` (that would change their global declarations,
sloppy mode and `this`).

**Tests.** `js_regressions` runs single scripts; module graphs would live in
`tests/js/<name>/main.mjs` with `<name>/main.stdout`, run through `run` in
both configurations, and a `compile` of each graph run whole. That changes
the existing `tests/js_regressions.rs` harness (no new test binary). The
first graphs: live bindings across a cycle, re-export through `export *`
with an ambiguity, a namespace, top-level await ordering, `import()` of a
bundled and an unbundled module, JSON.

**Order of work.** `run` first (it is the Test262 path with a file loader),
then `compile` bundling, then `--link runtime` embedding, then TypeScript
(all done).
Each step reports compile time, artifact size and startup for a small graph
and keeps every script's output byte-identical.

## Units that work in any store

Dynamic units today embed their store's layout as constants: the data
offsets of new names, the arena position of their data and the code-table
indices of their functions. A unit compiled for one store therefore cannot
be instantiated in another. For a cache shared across stores, a unit instead
imports immutable globals for its data base, its code-table base and one
global per name it adds, and the linker fills them when it instantiates the
unit: a name becomes `global.get` (a load from the instance) instead of an
immediate, and a table index an add. The cost is measured before this is
adopted; names used as property keys are the hot case. Scripts compiled as
whole modules are unaffected.

## import.meta and import()

Both are lowered through bindings whose names source cannot spell: a module
that uses `import.meta` declares `*import.meta*`, which the runtime
initializes with a null-prototype object when it registers the module (the
object is unobservable before first use, so creating it then is
equivalent); HostGetImportMetaProperties adds nothing in Test262, and `url`
in the browser and the CLI. `import(x)` becomes `__es.module_import(referrer,
x)`, where `referrer` reads `*referrer*`, the module's key, in module code,
and is undefined in scripts, which resolve against the key the host set with
`__es.module_set_referrer`. The prelude applies ToString to `x` and loads
the graph, then links and evaluates it in a reaction to the loading promise,
as ContinueDynamicImport does (never during the evaluation that called
`import()`), and resolves the promise with the namespace (adopting a `then`
export, as the specification's resolve function does); any failure rejects
it.

## Import attributes and JSON modules

`import()` takes its options argument (and trailing commas): the parser
keeps it on the `ImportCall` node, and the prelude applies the
specification's steps after ToString of the specifier: `options` must be an
object, `options.with` undefined or an object whose enumerable own values
are strings, and `type` is the only supported key (any other is a
SyntaxError). `type: "json"` loads a JSON module and `type: "text"` a text
module: the host checks the file is JSON, then compiles the synthesized
module `export default __es.module_parse("…")` (the prelude's captured
`JSON.parse`, so `__proto__` is an own property as JSON requires), or
`export default "…"` for text. They are keyed apart from a JavaScript module
at the same path (`json:` and `text:` prefixes).

Import and export declarations take the static `with { … }` clause (a line
terminator may precede `with`; keys are identifier names or strings, values
strings, duplicate keys an early error, a trailing comma allowed). The
parser keeps the attributes on the `ModuleSpecifier`, which with them is a
ModuleRequest record: `requests()`, import entries and export entries carry
it, so one specifier with two attribute sets is two requests. A module
record gets each request's load flags (`a`, beside the specifiers in `r`):
0 a JavaScript module, 1 JSON, 2 text, 3 an attribute key no host supports
(a SyntaxError when loading), 4 another `type` (a TypeError). The CLI's
TypeScript front end still rejects the static clause.

## Test262 adapter

- `scripts/test262.py`: module-flag tests are no longer blocked; their
  request carries `module: true` and the test's path, and negative tests may
  expect the `resolution` phase. Fixtures are not tests.
- `src/conformance.rs`: the request's `module` and `path` fields; the
  executor runs the harness as a script, then loads the test as the entry
  module through the Test262 loader and waits for its evaluation promise;
  `import()` from scripts uses the same loader.
- Phases: a parse or early error of the entry module is `parse`; a parse
  error of a dependency, or a resolution or link error, is `resolution`;
  errors while evaluating are `runtime`.

## Stages

1. This design.
2. Module parsing and lowering, static imports and exports with live
   bindings, cycles and synchronous evaluation; the Test262 adapter and
   loader. Measured on `language/module-code` and `language/import`,
   `language/export`.
3. Namespace objects.
4. Top-level await.
5. `import()` from scripts and modules; `import.meta`.
6. CLI `run` of module graphs and `compile` by static bundling (planned
   below; stages 2 to 5 and the dynamic import attributes are done).
7. Import attributes and JSON modules, if small; units that work in any
   store.

Each stage keeps every Test262 status of non-module tests, both
`js_regressions` configurations and the performance gate.
