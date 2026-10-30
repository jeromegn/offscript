# Separately compiled runtime

Status: stages 1–3 are in (see the end). The Test262 executor compiles every
case it can as a unit linked against a separately compiled runtime, in both
the shipping and the unoptimized configuration. `compile --link runtime` emits
a unit from the CLI and `run` links one; ordinary `compile` output stays a
whole, self-contained module. Lane S-runtime-split.

## Problem

Every generic-backend program is one Wasm module that contains the whole
runtime: the `wasm!` runtime in `vendor/jawsm/src/wasm.rs`, the JavaScript
preludes (`vendor/jawsm/prepend.js`, `src/javascript.js`,
`src/ecmascript/*.js`, `src/iterables.js`, `src/collections.js`) and the raw
helpers installed by `javascript::install` and `ecmascript::install`. At
`6b53c67` the minimal program `print(1);` compiles to 1,247,060 bytes with
2,161 functions, in about 4.3–4.9 CPU-seconds. Instrumenting
`backend::finish_with_module` on that program showed where the time goes:

| Stage | Optimized | Unoptimized (Test262 agent loop) |
| --- | ---: | ---: |
| Parse and lower all units (`start_scripts`) | 0.11 s | 0.11 s |
| Hoisting (walks every function) | 1.0–1.1 s | 1.0–1.1 s |
| Binding optimization | 2.8–4.3 s | — |
| Other module passes | 0.4–0.7 s | 0.03 s |
| WAT printing, EH conversion, encoding | 0.37 s | 0.37 s |

Lowering the user's program is negligible; nearly all of the cost is
module-wide passes revisiting the same runtime for every program.

Most of that turned out to be lookup overhead rather than pass work:
`WatModule::get_function` scanned every function, formatting each name, and
the cursor did so for every call whose arguments a pass inspected. Indexing
functions by name (output byte-identical) brought `print(1)` to 0.65–0.78
CPU-seconds and the Zoo workloads to 0.56–0.93 s. After that, hoisting takes
about 25 ms and binding optimization about 50 ms; printing, EH conversion and
encoding the 1.2 MB module (0.37 s) and Wasmtime's compilation of it (about
1.2 s even with the Test262 function cache, 2 s without) dominate, and every
Test262 variant or batch repeats both. The split removes both from every
case but the first one compiled by an executable.

## Units

A **runtime unit** (R) is everything that does not depend on the program:
the `wasm!` module, the preludes, the installed helpers and, for the
conformance executor, the runtime half of its instrumentation. It is lowered
and run through every pass once per *variant*:

- `script` or `test262` (instrumented) runtime, later `http`;
- the `JavascriptOptions` (shipping or unoptimized), because some passes
  change shared type layouts and ABIs (`function_tables` turns
  `Function.func` into an `i32` code index; `string_lengths` changes `String`).

A **script unit** (S) is one program: a script, or the Test262 harness, test
and drain. S is lowered and optimized alone, against R's interface, and
emitted as a small module that imports what it uses from R. Each program or
test gets a fresh `Store`, a fresh R instance and its S instance, so runtime
state never crosses programs. One compiled R `Module` serves any number of
stores.

## Compiling the runtime unit

R is built by the existing pipeline with an empty program and these changes:

- The JavaScript preludes and the installs are lowered first, so R's state is
  identical to the prefix every script compilation regenerates (below). In the
  whole-module path, installs ran after the user's program; their order does
  not change behavior, only data offsets.
- R exports every function, global, tag and table under its symbolic name in
  a namespace, plus `memory`. Every function is already reference-declared
  (`elem declare`), so exports add no trampolines or code.
- `fs_runtime_start` runs `install_globals`, marks the intrinsic registry
  ready and runs the preludes' top-level code. R's own `outer_init` remains,
  so R alone is still a complete program.
- The JS code tables (`$fs_js_code_table`, `$fs_scalar_code_table`) are
  declared without a maximum so units can append to them.
- A **manifest** records what script compilation cannot regenerate cheaply:
  the final text of every type, import-ready declarations of every exported
  function and global, a hash of every function and global definition, the
  final name table (offset and UTF-16 bytes), the end of R's data and slot
  caches, its memory size, each code table's length, and a fingerprint of the
  pre-pass state (below).

## Compiling a script unit

1. Regenerate the part of R that unit code can refer to (`unit_baseline`):
   `generate_module()` and the installs, about 20 ms. Unit code never calls
   the preludes' JavaScript functions directly (it reaches them through the
   global scope), so they are not lowered again (that took about 0.1 s). The
   data table, function-name counters (after R's passes, which also name
   functions) and template-site count come from the manifest, and the
   fingerprint of the result (names and signatures of functions, globals,
   types and data) must equal the manifest's.
2. Freeze it (`WasmTranslator::fork_unit`): the regenerated functions stay in
   the module for inspection by name (call signatures, and the few bodies
   whose contracts passes check, such as `new_number` and `fs_call_explicit`),
   but passes walk only unfrozen functions, and every other runtime body is
   dropped from the unit's view, so no pass can rewrite code the runtime
   shares. The unit starts with empty translator lists (`translated_functions`,
   async and generator functions), its own `init` and a fresh interner. A unit
   function shadows a frozen one of the same name.
3. Place data after R: the unit's first offset is R's data end, and R's final
   name table seeds the deduplication map, so a literal that R already has
   (including the names passes add, such as small array indices) gets R's
   offset. Property keys are canonical data offsets: one string must never
   have two.
4. Lower the unit's scripts and run the passes (table below).
5. Emit: R's types verbatim, then the unit's new types; imports for the R
   functions, globals, tags and tables the unit references; the unit's own
   definitions. A definition whose name R already has is dropped in favor of
   the import only if its printed text hashes to R's (deterministic helpers,
   pooled constants keyed by value); any other collision is an error.

Anything unexpected in this process (a fingerprint mismatch, a name
collision, unsupported syntax in split mode, a pass that cannot run on a
fragment) is a *split error*. The caller then compiles the program as one
module, exactly as before. Correctness never depends on the split succeeding.

## Linkage

Imports use the module name `ferroscript-runtime:<manifest hash>`, so a unit
can only link against the runtime it was compiled for; hosts find R by that
hash.

- **Memory.** R defines it. A unit's data lives in one passive segment that
  its entry copies to R's data end with `memory.init`, after growing memory as
  needed, and the entry moves `$free_memory_offset` (the scratch area, which
  must stay last) past it. Units do not use active segments, which would need
  the memory to be large enough before instantiation.
- **Names.** R keeps its own sorted reverse table and hash index; their
  addresses stay constants in R's code. The unit carries tables for its *new*
  names only and registers them in mutable R globals
  (`$fs_unit_data_start`, `$fs_unit_names`, `$fs_unit_index_offset`,
  `$fs_unit_index_mask`). `get_data_offset_str`, `fs_find_static_string`,
  `get_data_offset_static_str` and `offset_to_string` consult the unit table
  after a miss in R's, or by offset range; R's own search loops are
  unchanged. In a whole module these globals are immutable zeros that
  `lookups::specialize_configuration` folds, leaving dead branches and two
  unused helpers; the optimized reverse lookup, emitted as raw text that the
  folding cannot reach, has the unit branch only in a runtime (+3,160 bytes
  for `print(1)`, 0.25%, including pooled strings now named by value).
- **Code tables.** A unit's JS functions take indices from R's table length
  `N`. Its entry checks `table.size == N`, grows each table by its own count
  and copies its passive element segments in, so indices remain compile-time
  constants.
- **Entry.** The unit exports `wasi:cli/run@0.2.1#run`: data and table setup,
  then, inside the same JavaScript exception boundary as today's `outer_init`,
  `fs_runtime_start`, the unit's `init`, thenable processing and polling.
  The conformance unit re-exports R's `ferroscript.test.*` globals, so the
  executor reads phases and error kinds exactly as before.

## Passes

| Pass | Runtime unit | Script unit |
| --- | --- | --- |
| allocator | installs helpers | imported |
| hoisting, async/generator transformers, EH conversion | whole module | unit functions |
| bindings | prelude functions under R's `init` | unit functions under the unit's `init`; globals are dynamic lookups in both |
| numeric locals and helper inlining | whole module | unit functions; helper bodies read from the frozen runtime; generated helpers deduplicated by hash |
| constants, empty arguments, binding metadata | pools for R | the unit's own pools; equal pooled definitions are imported |
| constant strings, string lengths | type and helper changes | the same type changes (verified equal to R's), rewrites unit code only |
| lookups | R's name tables and caches | the unit's name tables; configuration constants folded from R's values |
| function tables, scalar arguments | R's code tables | indices from `N`, appended at entry |

## Hosts

- **Test262 executor.** `test262 compile` writes a unit, or a whole module
  after a split error; `test262 run` recognizes a unit by its import namespace
  and links it with R. `test262 batch` compiles each case as its own unit
  against one runtime and runs each in its own store; if any case cannot be
  compiled as a unit, the batch takes the whole-module path exactly as
  before, so failures and their splitting are unchanged. In the sample, the
  only cases compiled whole were async generators, which neither path
  supports. `FERROSCRIPT_UNITS=0` disables units;
  `FERROSCRIPT_UNITS_DEBUG=1` prints why a case was compiled whole.
- **CLI.** `compile` keeps emitting a whole, self-contained module: a unit
  only links with the runtime of the executable that compiled it, and
  dynamic linking costs steady-state speed, because Wasmtime cannot inline
  across modules and imported calls and globals are indirect. With the Zoo
  workloads compiled as units, the medians of three runs moved by −9%
  (richards), −12% (splay) and −4% (crypto) on a busy host whose same-binary
  spread was itself up to ±30%; that is too uncertain to quantify but enough
  not to make dynamic linking the default. `compile --link runtime` emits a
  unit for scripts (`print(1)`: 6,748 bytes), and `run` links one with the
  runtime, building it if needed. A static linker that merges a unit into R's
  Wasm would give `compile` both the unit's compile time and whole-module
  performance; it is not implemented.
- **HTTP.** Unchanged: whole modules. An `http` runtime variant (its own
  preludes and dispatcher) would follow the CLI's `compile` path; servers
  compile once and run long, so the gain is compile time only.

The runtime's Wasm, manifest and Wasmtime-compiled native code are kept in
the runner's private cache directory (`FERROSCRIPT_TEST262_CACHE_DIR`,
verified as for the function cache) when the runner provides one; a runner
that asks for its own cache never falls back to another. Otherwise they are
kept in `runtimes/` under `$FERROSCRIPT_CACHE_DIR`, `$XDG_CACHE_HOME/ferroscript`
or `~/.cache/ferroscript`, which must be a 0700 directory owned by the user
(`src/runtime_cache.rs`, Linux only; `rustix` is now an ordinary Linux
dependency). Entries are named by variant, options and the executable's path,
size, modification time and inode; native code is also keyed by the runtime's
hash and the engine's compatibility hash, and Wasmtime rejects incompatible
artifacts. Files are written to a temporary name and renamed, read only if
they are regular, unlinked elsewhere, mode 0600 and owned by the user, and at
most 48 are kept, oldest first. Any failure is a miss, and a process then
builds its runtime once (about 0.6 s of Ferro compilation plus Wasmtime's),
no more than the whole module it replaces. With a warm cache,
`compile --link runtime print(1)` takes 0.02 s and running the result 0.02 s
(a whole module: 0.65–0.9 s and about 2–3 s).

## Dynamic units

`Function`, `AsyncFunction`, `GeneratorFunction` and `AsyncGeneratorFunction`
compile their source as a further unit in the running store
(`src/dynamic.rs`, `src/dynamic.js`). Only a separately compiled runtime has
this: its build adds the support, while whole modules keep their stubs and
are byte-identical to before.

- **Host.** The runtime finds the compiler in a mutable funcref global,
  `$fs_dynamic_compiler`, which a host with a compiler sets after
  instantiating the runtime (`dynamic::enable`). A host without one leaves it
  null, and the constructors throw an EvalError; nothing extra is imported, so
  instantiation never fails for lack of a compiler.
- **Arguments.** `__fsDynamicFunction` (JavaScript) applies ToString to the
  parameters and body in order; `__fsDynamicCompile` (native) copies both to
  scratch memory and calls the host. The host parses the parameters and the
  body each on their own, then together, each time requiring exactly one
  function expression of the requested kind, so neither part can close the
  other's syntax; any failure is a SyntaxError. The unit compiles
  `(function (P\n) {\nbody\n})` (an anonymous expression, so `anonymous` is
  not bound inside) and returns its completion value, the new function. The
  native then names it `anonymous` and applies `newTarget.prototype`.
- **Link state.** The host keeps, per store, an arena of memory it grows
  itself, beyond anything the runtime's allocators hand out. A unit's data is
  placed there before it runs. Its new names join the linked-unit name table
  and hash index, which move to the arena on first use and then grow
  geometrically; the runtime's existing unit lookups find them unchanged.
  Code-table indices continue from the tables' current length.
- **Canonical names.** A property key is a name's data offset, or a key local
  to one map for strings that were not names. A dynamic unit adds names after
  maps may already hold such a string under a local key, which would then be
  found under two keys. The runtime therefore records every string a map
  interns locally in an 8 KiB Bloom filter, and a unit whose new names may
  have been interned that way is refused (TypeError, "not supported") rather
  than compiled wrong.
- **Compilation.** A process-wide compiler thread with the compiler's stack
  keeps its runtime between requests. With a warm runtime cache, a unit for
  new source costs about 8 ms (Ferro compilation of a small unit, Wasmtime
  compilation and instantiation) and retains about 50 KiB in its store
  (instance, code and data): 1,000 distinct `new Function` calls plus 1,000
  evaluations of distinct sources took 15.4 s and peaked at 163 MiB RSS.
  Wasmtime frees instances only with their store.
- **Reuse.** A unit depends only on names that stay canonical once linked,
  so a store keeps the entries of its last 256 units by kind, flags and
  source, and evaluating the same source again runs the same instance: it
  links its tables once, and saves and restores its completion and caller
  context around each run, so a recursive evaluation of the same source is
  safe. With the same 1,000 evaluations of one source, the run above took
  10.3 s and peaked at 114 MiB. Nothing is cached across stores: a unit's
  code embeds its store's name offsets and table positions.

Indirect eval (`(0, eval)(src)`, `globalThis.eval(src)`, an alias) is the
global `eval`, a native that returns a non-string argument unchanged and
otherwise compiles the source as an eval unit. The translator's eval mode
performs EvalDeclarationInstantiation for the global environment: sloppy var
and function bindings are validated as for scripts and created as deletable
global properties (the runtime build patches `fs_declare_binding` to add
`$fs_eval_configurable` to their attributes, set only while those bindings
are declared); lexical declarations live in a new environment; strict eval
code declares everything there. The completion value follows UpdateEmpty:
expression statements set it, `if`, loops, `switch` and `try` reset it to
undefined, and a normally completing `finally` keeps the try's value.
`new eval()` is an ordinary construction (TypeError), no longer rejected as
direct eval. Known gaps: functions declared by sloppy eval close over the
global scope rather than the eval's lexical environment, and redeclaring an
existing configurable global function keeps its old attributes.

Measured on `built-ins/eval`, `built-ins/Function`, `language/eval-code` and
the 99 `resizableArrayBufferUtils.js` dependents under `built-ins/TypedArray`
(1,565 variants, shipping configuration), with no regressions:

| Selection | Before | Dynamic functions | And indirect eval |
| --- | ---: | ---: | ---: |
| `built-ins/Function` | 392 / 893 | 641 | 642 |
| TypedArray `resizableArrayBufferUtils.js` dependents | 2 / 198 | 196 | 196 |
| `built-ins/eval` | 0 / 20 | 0 | 18 |
| `language/eval-code/indirect` | 10 / 118 | 10 | 108 |
| `language/eval-code/direct` | 0 / 336 | 0 | 0 |
| Total | 404 / 1,565 | 847 | 964 |

The stratified sample gained 12 passes (472 to 484) in both configurations.
The remaining `built-ins/Function` failures are mostly regular-expression
literals (142), `$262.createRealm` (28) and restricted `arguments`/`caller`
(19); nearly all of `language/eval-code/direct` is direct eval.

## Direct eval

Units lower `eval(...)` calls (whole modules still reject them, so their
output is unchanged). The call evaluates the callee and arguments, then calls
`$fs_direct_eval` with the current `$scope`, the variable environment (saved
in a local by functions that contain a direct eval; the parameter scope while
lowering parameters; the global scope at top level), `this` and flags for
strictness, function context and non-arrow parameter lists. If the callee is
not the `eval` the runtime installed, the call is ordinary. Otherwise the
runtime passes the context through globals that the unit copies when it
starts, so nested direct evals work. The unit is parsed as direct eval code
(strict when the caller is) and performs EvalDeclarationInstantiation: a var
or function name declared by a let, const or class between the call and the
variable environment is a SyntaxError (catch parameters may be shadowed), as
is a sloppy eval in a non-arrow parameter list declaring `arguments`; var and
function bindings go to the variable environment and lexical ones to a new
environment under the caller's. The binding optimizer treats a function that
calls `$fs_direct_eval`, and with it every enclosing function, as opaque, so
their bindings stay in `Scope` storage; no other function is affected.

With direct eval, the eval targets reached 1,229 of 1,565 passes
(`language/eval-code/direct` 255 of 336; most of the rest are async
generators, which the runtime does not support). The other 1,313 Test262
files that call `eval` or `Function` (1,982 variants, outside staging) went
from 233 to 1,402 passes with no regressions, most in `language/statements`
(85 to 400), `language/expressions` (48 to 340) and `annexB/language` (8 to
251). The stratified sample went from 472 to 505 passes in both
configurations.

## Compiling more code into a running instance

The same mechanism is the foundation for code that appears at run time:

- **Indirect eval and `Function()`.** Implemented as described in "Dynamic
  units" above: one linked-unit name table that grows, rather than a list.
- **Direct eval** (`eval(src)` where `eval` is the intrinsic). Implemented
  in units as below, except that eval code using `new.target`, `super` or
  private names in a function (which needs the caller's function or class
  context) is refused with a TypeError, var bindings it creates in a
  function are not deletable, and functions it declares close over the
  variable environment rather than its own lexical one. The design:
  1. *Call site.* A call whose callee is the identifier `eval` (also
     parenthesized) evaluates the callee and arguments as usual, then calls
     the runtime with the callee, the arguments, the current `$scope` (the
     lexical environment), the function's variable-environment scope, `this`,
     `new.target` and static flags: caller strictness, and whether the code
     is in a function, a method, a derived constructor, a class field
     initializer or a parameter list (these decide the early errors for
     `new.target`, `super` and `arguments`). If the callee is not the
     intrinsic `eval`, which the runtime records when it installs it, the
     call is ordinary.
  2. *Addressable bindings.* Eval code resolves the caller's names through
     the scope chain, so a function that contains a direct eval, and every
     function lexically enclosing one, keeps its bindings in `Scope`
     storage: the binding optimizer treats them as opaque, and they
     materialize `arguments` when they have one. Other functions keep every
     optimization. The unoptimized configuration needs no change.
  3. *The unit.* Its entry takes the two scopes, `this` and `new.target`.
     `init` starts with the lexical environment `new_scope(scope)`. Sloppy var
     and function declarations are hoisted into the variable environment
     (strict ones stay in the new environment), after the
     EvalDeclarationInstantiation checks: no var may collide with a lexical
     declaration between the two scopes (SyntaxError), and global ones use
     the script validations. Var bindings that sloppy direct eval creates in
     a function are deletable, which needs a scope-entry flag. `this` and
     `new.target` at the unit's top level read unit globals the entry sets;
     functions declared by the eval close over its lexical environment.
  4. *Strictness.* Eval code is strict if the caller is or its own directive
     prologue says so; a strict caller's eval is parsed in strict mode
     rather than by prefixing a directive, which would change the completion
     value.
  5. *Private names.* Code in a class body can name its private fields; until
     the private environment is passed too, such sources are refused
     (TypeError) instead of resolved wrongly.
  6. *Cost.* Each direct eval compiles a unit (about 8 ms); a cache keyed by
     source, caller flags and link state would serve repeated evaluations in
     one store, and must be bounded.
- **Modules.** Each module record compiles to a unit; the host links the
  graph, instantiating units in dependency order, with environment records
  passed or registered at run time.
- **Realms.** A realm is another R instance in the same store: fresh
  intrinsics, with canonical GC types shared, so objects cross freely.
  Function objects hold a code index into their own realm's table, so a call
  across realms must dispatch through the callee's realm (for example, a realm
  reference beside the index) before this can work.

## Stages

1. This design. Done.
2. Frozen functions and a function-name index in `tarnik-ast`; the runtime
   build, manifest, cache and unit compiler for the unoptimized
   configuration; the Test262 executor in that configuration. Done.
3. The optimized passes on fragments: `function_tables::lower` and
   `call_arguments::lower` take the runtime tables' entries or length; string
   pools are named by value; numeric analysis sees frozen signatures. The
   executor in the shipping configuration; `compile --link runtime`. Done.
4. The CLI cache in a private user directory. Done. Remaining: a static
   linker for `compile`; the `http` runtime variant; more than one unit per
   store (the registry above) for eval, `Function()` and modules.

Each stage keeps every Test262 status, both `js_regressions` configurations
and the performance gate.

## Measurements

Shared host, other agents running; CPU time unless noted.

| Measurement | `6b53c67` | After |
| --- | ---: | ---: |
| `compile print(1)` | 4.3–4.9 s, 1,247,060 bytes | 0.65–0.90 s, 1,250,220 bytes |
| `compile` Zoo workloads | 3.8–6.8 s | 0.56–0.93 s |
| `compile --link runtime print(1)`: no cache / warm cache | — | 0.61–0.73 s / 0.02 s, 6,748 bytes |
| `run` that unit: no cache / warm cache | — | 3.2–3.4 s / 0.02 s wall |
| One-file `agent-test262.sh`, unoptimized: wall / batch process | 2.7 s / 1.67 s | 1.0–1.1 s / 0.17–0.23 s |
| The same, shipping configuration | 8.2 s / 7.07 s | 1.0–1.1 s / 0.16–0.24 s |
| `test262 compile` + `test262 run`, one case, warm cache | 0.52 s + 1.17 s | 0.11 s + 0.04 s |
| Stratified sample (559 variants), shipping configuration | 145 s | 12.0–20.4 s |
| Stratified sample, unoptimized | 22.1 s (units off) | 11.9–13.4 s |

The index alone (byte-identical output) took the shipping sample from 145 s
to 38 s; units took it to 11–20 s. All 559 sample statuses (463 passes)
matched the baseline in both configurations, and after rebasing onto trunk
`7abb055` all 559 (472 passes) matched the recorded trunk statuses, with
units and with `FERROSCRIPT_UNITS=0`. Two broader shipping-configuration
selections also matched the full-suite baseline variant for variant: 4,271
variants (tagged templates, template literals, `Promise`, `JSON.stringify`,
async functions and arrows, generators, `Function.prototype`, `for-of`,
`try`, string literals, Annex B `String`; 3,810 passes) in 60 s, and 13,201
(`Array.prototype`, `String.prototype`, `Object.defineProperty`, object
literals, `Date.prototype`; 11,333 passes) in 342 s, both with four
workers. A batch process with a warm
cache took 0.15–0.22 s while every unit compilation lowered the preludes
again; regenerating only what units refer to brought it to 0.13–0.18 s, a
one-case `test262 compile` to 0.09 s and a 32-case batch to 1.1–1.2 s (3.6 s
whole). Of a one-case compilation's 71 ms, `generate_module()` takes 17 ms,
the passes 17 ms, and printing, EH conversion and encoding 19 ms. The
runtime's native module is about 5 MB on disk and its manifest 0.5 MB.
