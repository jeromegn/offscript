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
5. Emit: the R types the unit names (with the types they name, each R's
   whole recursion group, verbatim and in R's order), then the unit's new
   types; imports for the R functions, globals, tags and tables the unit
   references; the unit's own definitions (encoded from their syntax trees,
   docs/compiler-throughput.md). A definition whose name R already has is dropped in favor of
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
  `$fs_unit_index_size`). `get_data_offset_str`, `fs_find_static_string`,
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
  before, so failures and their splitting are unchanged. The runtime unit
  always carries the async generator driver, which whole modules include
  only when a script uses async iteration, so those scripts link as units
  too. `FERROSCRIPT_UNITS=0` disables units;
  `FERROSCRIPT_UNITS_DEBUG=1` prints why a case was compiled whole.
- **CLI.** `compile` keeps emitting a whole, self-contained module: a unit
  only links with the runtime of the executable that compiled it.
  `compile --link runtime` emits a unit for scripts (`print(1)`: 6,748
  bytes), and `run` links one with the runtime, building it if needed. See
  "Speed of linked output" for what dynamic linking costs at steady state. A
  static linker that merges a unit into R's Wasm would give `compile` both
  the unit's compile time and a self-contained module; it is not
  implemented.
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
dependency). Entries are named by variant, options, a hash of the
executable's path (`-p…`) and a hash of its path, size, modification time,
device and inode (`-b…`, the build); native code is also keyed by the
runtime's hash and the engine's compatibility hash, and Wasmtime rejects
incompatible artifacts. Files are written to a temporary name and renamed,
read only if they are regular, unlinked elsewhere, mode 0600 and owned by
the user. Storing a build's runtime removes every entry of older builds of
the same executable path (they can never load again), so rebuilding a binary
keeps one entry per variant and options, about 11.8 MB for the script
runtime (1.43 MB Wasm, 0.97 MB manifest, 9.4 MB native code); across
executables at most 48 files are kept, oldest first. Any failure is a miss, and a process then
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
- **Link state.** Each store has an arena of memory beyond anything the
  runtime's allocators hand out, whose bounds are runtime globals
  (`$fs_arena_start`, `$fs_arena_end`) that the host and the runtime both
  allocate from (`dynamic::allocate`, `$fs_arena_allocate`, which grows
  memory itself). A unit's data is placed there before it runs. Its new names
  join the linked-unit name table and hash index, which move to the arena on
  first use and then grow geometrically (`$fs_unit_names_capacity`,
  `$fs_unit_index_count`); the runtime's existing unit lookups find them
  unchanged. Code-table indices continue from the tables' current length.
  The store keeps the table's names as a list that requests share
  (`State::names`), and each compiler thread keeps them as an offsets layer
  that grows by what was added since (`units::store_names`; see
  docs/compiler-throughput.md). The runtime appends run-time names to the
  same table while the program runs, so `dynamic::link_names` extends the
  list by the entries added since it last read the table, in the same
  generation, rather than reading it again: run-time names reach the
  compiler's layer incrementally too. Linking a cached script unit needs
  only the table's digest (below). Measurements are in docs/object-model.md,
  "Run-time names".

  The host reserves 16 KiB plus three times a source's bytes before
  compiling it (docs/compiler-throughput.md). When the arena's rest is
  smaller and the arena ends where memory does, `dynamic::unit_arena` grows
  it in place instead of starting a fresh region, which would leave that
  rest unused for good. A source too large for the scratch area is staged in
  pages at the end of memory (`$fs_dynamic_staging`), which every later
  source that fits reuses: the host copies the source before it runs any
  code. Units' data is never freed. A closure used to address its source
  descriptor with 23 bits of words, so a unit whose data lay beyond 32 MiB
  could not be linked ("Dynamic compilation of this source is not
  supported"); it now keeps the full address (`Function.source`,
  docs/function-tostring.md). Octane's CodeLoad, which evaluates a new
  95 KB jQuery source and an 8 KB Closure source each iteration, grew memory
  by about 512 KiB per iteration (three staging pages and a fresh 5-page
  region) and failed at about the 62nd; it now grows by the 31 KB its units
  keep, 7.5 MB after its 200 iterations.
- **Canonical names.** A property key is a name's data offset, or a key local
  to one map for strings that were not names. A string first used as a key
  at run time (`JSON.parse` keys, `o[k]`, `globalThis[name] = v`,
  `defineProperty`) becomes a *run-time name* (docs/object-model.md,
  "Run-time names"): the runtime copies its text into the arena and appends
  it to the linked-unit name table and index itself (`$fs_runtime_name`, raw
  WAT that `dynamic::install` puts in place of a stub returning 0), with no
  host call. Its offset is then its key in every map, and a dynamic unit
  compiled later that names it gets that offset from the table like any
  linked name. Offsets stay increasing, so the table stays ordered: a unit's
  data and a run-time name's text are both allocated from the arena's
  start. At most 16,384 run-time names of at most 64 units each, 512 KiB of
  text in all, are registered; past that, and for longer strings, keys stay
  map-local. In a whole module the stub stays, and every such key is
  map-local.

  A dynamic unit can still add a name after maps hold that string under a
  local key, which would then be found under two keys. The runtime therefore
  records every string a map interns locally in an 8 KiB Bloom filter, and
  the host checks a unit's names against it when it links the unit
  (`dynamic::interned_names`):
  - Every string of a unit's data is one of its names, string literals
    included. One that the unit's code only turns into string values
    (`units::value_names`, read from its encoded Wasm only once a name hits
    the filter: each `i32.const OFFSET` is followed by `i32.const LENGTH` and
    `struct.new $StaticString` or a call of the imported
    `new_static_string`) stays out of the name tables: a lookup with it takes
    the string path and finds the map's own key. Octane's code-load evaluates
    jQuery, whose `class2type["[object " + name + "]"]` interns
    `"[object Function]"`, then the Closure Library, which compares with that
    literal (`bench/repros/make-code-load-repro.py`, order b). A script unit
    linked from the cache has no Wasm to read, so a hit there is a key.
  - A unit that uses such a string as a property key or binding name is
    still refused (TypeError, "Dynamic compilation of this source is not
    supported"; `FERROSCRIPT_UNITS_DEBUG=1` names the string) rather than
    compiled wrong. With run-time names this needs a key of more than 64
    units or one created past the budget. Before them it broke a common
    page pattern: an earlier script creates keys at run time (`var config =
    JSON.parse('{"apiKey": 7}')`, `o["dyn" + "Key"] = 1`, `globalThis[name]
    = v`) and an inline script or eval code names them (`config.apiKey`,
    `o.dynKey`, `name`): `ferroscript run data.js --inline inline.js`. And
    after about 10,000 such keys the filter was full enough that most new
    names of any eval hit it: 300 evals of fresh names after parsing 10,000
    one-key JSON documents failed on trunk and pass now (30,000 documents
    pass too while the budget holds; past it the filter fills again).
  The bug lane's tests, `units::tests::dynamic_units_find_keys_maps_created_at_run_time`
  (reads, writes, `in`, descriptors, delete, prototypes, globals, `with`,
  spread, Proxy targets, for-in) and `tests/cli.rs`
  `inline_scripts_read_keys_created_at_run_time`, match QuickJS-NG and pass
  with run-time names. (Branch `agent/realworld-bugs-late-names` had an
  alternative: the host registers such names as *late names*, and a lookup
  by a canonical key that misses in an entry map re-keys the map's local
  entry. Run-time names keep the objects compact instead, and need no check
  on lookups.)

  A cached script unit's link record (`dynamic::encode_script_unit`) holds
  the SHA-256 chained over the name table's entries when it was compiled
  (`names_digest`), and links only into a store with the same digest, as
  well as the same data start and table length: run-time names make the
  table depend on what code ran, not only on the scripts linked. A page
  links its external scripts before any runs, so their records still match
  on every visit.
- **Compilation.** Compiler threads with the compiler's stack keep their
  runtime views between requests (`units::on_compiler_thread`: a pool of
  up to two idle threads, shared by dynamic units and the library's compile
  entries). A unit's view of the runtime holds
  function signatures and the few bodies the passes read (`READ_BODIES`);
  the baseline drops every other body and its locals once, so forking a
  unit copies no runtime code, and the passes take the forked module rather
  than copying it again. Passes that rewrite runtime functions
  (`constant_strings`, `string_lengths`) leave frozen ones alone, since a
  unit links the runtime's rewritten copies, and a unit whose passes wrote
  into a shared runtime body is refused. Program units compile to the same
  bytes as before (the 57 `tests/js` scripts that `compile --link runtime`
  accepts and three Zoo workloads, after normalizing the runtime id), and a
  Test262 case with the usual harness compiles in 51.5 ms instead of 57 ms.
- **Literals.** Eval code that is one literal expression statement (a
  number, optionally negated, a string, a boolean or `null`, optionally
  parenthesized, with surrounding whitespace and an optional semicolon;
  sources starting otherwise are not parsed for this) has no effects
  and a known completion value, so the host parses it as the unit compiler
  would and hands the value to the runtime through `fs_dynamic_literal`
  without compiling anything. A string becomes a GC string, so it retains
  nothing once unreachable. Reused units are looked up first, and literals
  never enter the reuse map. Any parse error still goes through the unit
  compiler and becomes a SyntaxError. Identifiers are not literals: they
  need the caller's scope (`undefined` can be shadowed). A regular
  expression literal is recognized on the UTF-16 source as
  RegularExpressionLiteral delimits it (so lone surrogates work, which the
  UTF-8 parser cannot take), with ASCII flags; the runtime's literal entry
  then validates and compiles it with `fs_regexp_record`, whose pattern and
  flag errors are SyntaxErrors as the early errors would be, and creates a
  new RegExp object each time.
- **Reuse.** A unit depends only on names that stay canonical once linked,
  so a store keeps the entry of every unit it linked, by the SHA-256 of its
  kind, flags and source (the store keeps no copy of the source), and
  evaluating the same source again runs the same instance: it
  links its tables once, and saves and restores its completion and caller
  context around each run, so a recursive evaluation of the same source is
  safe. The map has one entry per unit the store keeps, which leaves when
  the unit is released (docs/dynamic-unit-memory.md); an earlier 256-entry
  bound freed no unit
  and made a program cycling through 300 sources compile one per
  evaluation: 300 sources evaluated 8 times took 11.9 s and peaked at
  173 MiB with the bound, and 1.5 s and 71 MiB without. Nothing is cached
  across stores: a unit's code embeds its store's name offsets and table
  positions.

### Cost of a dynamic unit

Measured on one CPU of a shared host with a warm runtime cache, evaluating
distinct sources `var qN = N; qN + 1`:

| Phase, median per unit | Before | After |
| --- | ---: | ---: |
| Ferro: fork the runtime view | — | 1.16 ms |
| Ferro: lowering, passes and tables | — | 0.66 ms |
| Ferro: printing, EH conversion, WAT parsing, freeing | — | 0.82 ms |
| Wasmtime `Module::new` | — | 2.32 ms |
| Total, 1,000 distinct sources | 6.06 s, 117.7 MiB peak | 5.10 s, 104.7 MiB peak |

(The phase split was measured only after the change; under load the old
fork, second module copy and per-unit body dropping took 4.2, 1.1 and
0.5 ms.) 4,000 distinct literal evaluations (2,000 numbers and 2,000
strings) took 33.1 s and peaked at 250 MiB before the literal path, and
0.03 s and 35 MiB after. `language/literals/regexp/S7.8.5_A1.1_T2` and its
siblings evaluate 65,521 distinct regular expression literals each, about
850 s as units (13 ms each, measured by the regular expression lane); with
the literal path `S7.8.5_A1.1_T2` takes 0.56 s and peaks at 37 MiB.

`Module::new` for the measured unit (6.6 KB of Wasm: two functions, 90 types
and 19 imports) takes 2.65 ms in isolation: a module with only its type
section takes 0.65 ms, adding the imports 1.06 ms. Cranelift's `none`
optimization level would save 0.6 ms and disabling inlining 0.35 ms, but
both are engine settings, and units must share the runtime's engine and
store, so they would slow the runtime and every program. What is left to
remove, in expected order of benefit:

- Prune each unit's type section to the rec groups its code and imports
  reach (it now carries all of the runtime's): less of the 0.65 ms of type
  processing and of the 16 KiB of type metadata each unit keeps. (Done:
  docs/compiler-throughput.md.)
- Fork the next runtime view on the compiler thread while the host runs
  Wasmtime: 1.2 ms off each evaluation's latency, not its CPU time.
- A layered module in `tarnik-ast` whose frozen functions are shared rather
  than copied would remove the fork altogether; it touches every function
  lookup. (Functions are now shared copy-on-write, which removed most of
  the fork: docs/compiler-throughput.md.)
- Emitting binary Wasm directly instead of WAT would save at most the
  0.6 ms of printing and parsing. (Done: docs/compiler-throughput.md.)

### Retention

Eval and `Function` units that nothing can run any more are now released
while the program runs (`dynamic::release_units`, docs/dynamic-unit-memory.md);
what follows describes the retention before that, which still applies to
units that stay referenced.

Wasmtime frees an instance, and the compiled module it keeps alive, only
with its store; there is no API to drop one instance. Each distinct unit
therefore stays for the store's life. Going from 300 to 2,400 distinct
sources raised peak RSS from 70.6 to 174.2 MiB, 50.5 KiB per unit. Nearly
all of it is the compiled module: 500 copies of the measured unit's module
in one engine retain 54 KiB each (its serialized image is 22.7 KB), against
16 KiB for a module with only the same type section and 20 KiB with the
imports too. The instance, its globals, table slots and the unit's arena
data are small by comparison. So a store that evaluates N distinct
non-literal sources keeps about 50 KiB × N: 65,521 would be about 3.2 GiB.

The hosts with a compiler are `run` (one program per process) and the
Test262 executor (one store per case). The HTTP runtime has none (`eval`
throws an EvalError), and its session store lives across requests, so
enabling dynamic code there would need one of the mitigations below.
Literal sources and repeated sources create no units. Possible mitigations,
none applied because each changes behavior:

1. *A per-store budget*, by units or bytes and set by the host, beyond which
   a new source throws (a RangeError such as "dynamic code budget
   exhausted"). Deterministic and visible, and it bounds both memory and
   the reuse map; it fails programs that legitimately evaluate many
   distinct sources. A host option (`--max-dynamic-units`) with no limit
   for `run` and a limit for servers would keep today's behavior where it
   is safe.
2. *Recycling stores at safe points*, such as an HTTP session between
   requests once over budget. Only valid where the host already promises
   no state survives (disposable workers); a script's globals live in its
   store, so the CLI has no safe point.
3. *Not compiling one-shot code*: an interpreter for eval code that runs
   once, compiling a source only when it is evaluated again. This removes
   both the compile latency and the retention for most eval code, at the
   cost of a second execution engine.
4. *Smaller units*: the type pruning above, and fewer trampolines, cut the
   constant but not the growth.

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

The call site also passes `new.target` when the function has its own (an
arrow containing a direct eval captures it, as it captures `this`) and flags
for a derived constructor and a class field initializer; the runtime adds
whether a home object is current. The unit's `init` has `$this` and
`$new_target` locals, so `new.target` and super property accesses lower as
in a function. PerformEval's early errors follow the context: `new.target`
outside a function, a super property outside a method, a super call outside
a derived constructor, `arguments` in a field initializer and an undeclared
private name are SyntaxErrors. Field initializers see an undefined
`new.target`, as static ones already did.

With direct eval, the eval targets reached 1,229 of 1,565 passes
(`language/eval-code/direct` 255 of 336; most of the rest are async
generators, which the runtime does not support). The other 1,313 Test262
files that call `eval` or `Function` (1,982 variants, outside staging) went
from 233 to 1,402 passes with no regressions, most in `language/statements`
(85 to 400), `language/expressions` (48 to 340) and `annexB/language` (8 to
251). The stratified sample went from 472 to 505 passes in both
configurations. The caller's function context took the eval targets to
1,249 and the other files to 1,506; fixing computed super reads in
expressions (`10 + super[k]` left an extra value and failed validation) and
`new.target` in field initializers took `language/expressions/super`,
`new.target` and the class directories plus those files from 1,724 to 1,756
of 2,200, with no regressions.

## Compiling more code into a running instance

The same mechanism is the foundation for code that appears at run time:

- **Indirect eval and `Function()`.** Implemented as described in "Dynamic
  units" above: one linked-unit name table that grows, rather than a list.
- **Direct eval** (`eval(src)` where `eval` is the intrinsic). Implemented
  in units as below, except that eval code containing a `super()` call or a
  private name is refused with a TypeError (it needs the caller's
  constructor state or private environment), var bindings it creates in a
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
  6. *Cost.* Each distinct source compiles a unit (about 5 ms, "Cost of a
     dynamic unit"); the store's reuse map serves repeated evaluations, and
     literal sources compile nothing.
- **Modules.** Each module record compiles to a unit; the host links the
  graph, instantiating units in dependency order, with environment records
  passed or registered at run time.
- **Realms.** A realm is another R instance in the same store: fresh
  intrinsics, with canonical GC types shared, so objects cross freely.
  Function objects hold a code index into their own realm's table, so a call
  across realms must dispatch through the callee's realm (for example, a realm
  reference beside the index) before this can work.

## Speed of linked output

The same workload compiled whole and with `--link runtime`, run by one
binary on two pinned CPUs of a shared host (Zoo scores, higher is better):

| Workload | Whole | Linked | Linked / whole |
| --- | ---: | ---: | ---: |
| richards (15 interleaved pairs) | 337 | 342 | +3.2% (median of pair ratios) |
| splay (15 interleaved pairs) | 1,361 | 1,311 | −3.7% |
| deltablue (7 rotated runs) | 330 | 334 | +1.2% |

Same-configuration runs spread by ±10% or more, so none of these is
distinguishable from zero. The earlier −9% (richards) and −12% (splay) were
medians of three unpaired runs on a busier host and did not reproduce.
With Wasmtime's inlining disabled, whole richards scored 349 (−15.5%) and
deltablue 295 (−10.6%), while splay did not move; linked output lost about
as much (338 and 304). So inlining matters, and linked output keeps
most of it, presumably because what gets inlined in these workloads is
mostly runtime helpers calling runtime helpers, which stay inside R.

What linked output gives up, where a program would feel it:

- *Calls into the runtime are imports.* An imported call loads the callee's
  context and code pointer and calls indirectly, where a whole module calls
  directly; and Wasmtime cannot inline a runtime helper into program code.
  Code dominated by tiny helper calls from the program's own functions
  (small arithmetic or property helpers in a hot loop) pays most.
- *Runtime globals are imported*, one more load per access.
- *Program-wide passes stop at the unit boundary*: the runtime keeps every
  function and export rather than what one program needs, and its
  configuration is folded at R build time rather than per program.

`run` itself (compile and execute in one process; `--link runtime` now
makes it link a script too) on one CPU of a shared host, three runs, warm
runtime cache, user-space instructions from `perf stat`:

| Workload | Whole: instructions, wall, peak RSS | Linked: instructions, wall, peak RSS |
| --- | ---: | ---: |
| `print(1)` | 40.9 G, 6.07 s, 1,050 MiB | 0.24 G, 0.09 s, 78 MiB |
| richards | 70.3 G, 8.36 s, 1,206 MiB | 38.1 G, 2.27 s, 83 MiB |
| deltablue | 76.5 G, 8.01 s, 1,235 MiB | 27.5 G, 2.39 s, 104 MiB |
| crypto | 207.5 G, 19.4 s, 1,307 MiB | 167.8 G, 12.9 s, 166 MiB |
| raytrace | 93.0 G, 11.2 s, 1,237 MiB | 51.4 G, 4.51 s, 122 MiB |
| navier-stokes | 88.7 G, 10.0 s, 1,222 MiB | 46.6 G, 3.67 s, 120 MiB |
| splay | 70.3 G, 10.1 s, 1,181 MiB | 29.9 G, 3.87 s, 709 MiB |

A whole `run` spends about 40 G instructions and 1 GB of memory before the
program starts, almost all of it Cranelift compiling the runtime's ~2,500
functions; a linked one loads the runtime's cached native code. Splay's
linked peak is its own heap.

Startup goes the other way: `compile --link runtime` takes 0.02 s instead of
0.65–0.9 s, and running the result 0.02 s instead of 2–3 s, because R's
native code is cached. A linked module is not self-contained, though: it
runs only with the executable (and runtime cache) that produced it.

Decision (implemented): `run file.js`, which compiles and runs in one
process, links JavaScript-mode programs by default, which also gives them
`eval` and `Function`; `run --link whole` opts back into whole-module
execution, and native TypeScript, HTTP and `--regexp-engine`/`--normalizer`
programs always run whole. `compile` keeps emitting whole modules, which
are what gets deployed and run elsewhere, until a static linker can merge a
unit into R's Wasm. That linker would also remove the import costs above,
since calls into R become internal again.

## Eval and Function in whole-module output

A whole module is closed: its passes see the whole program, so they drop or
specialize runtime code it does not use, fold configuration, number function
tables exactly and lay out data (and with it every property key) for that
program alone; nothing is exported. A dynamic unit needs the opposite: it is
compiled against a known layout and imports everything it touches. Making
whole output support `eval` and `Function` would need:

1. *A layout description in the output*, like R's manifest (types, the
   canonical names and their offsets, data end, table lengths, function name
   counters, template sites), as a custom section, because the layout depends
   on that program's passes.
2. *Exports of every function, global, table, memory and tag a unit may
   import*, with growable tables and mutable globals where units write them.
   R exports all of them; a whole module would export about as many, so
   dead-code elimination of the runtime would effectively stop.
3. *Open-world passes*: function-table lowering continuing indices at run
   time, the same scalar call ABI for units, the binding optimizer's opaque
   treatment (already per eval caller), and the dynamic support (compiler
   global, arena, Bloom filter, literal entry) installed as in R's build.
4. *A host with the compiler*: `run` could provide it; plain Wasmtime or
   another embedder would get the EvalError path.

Whether a program needs this cannot be decided statically: `Function` is
reachable as `(function () {}).constructor` and through every function
prototype, so it would have to be opt-in (`compile --dynamic`) or triggered
by a conservative scan, and either way programs that never evaluate code
would pay for the exports unless they are left out. Items 1 to 3 are what a
statically linked unit (S merged into R, R's exports and manifest kept)
already has, so the static linker above is the practical route: one module,
direct calls from the program into the runtime, and dynamic units link
against it as they link against R today. Programs compiled without it keep
today's byte-identical output.

## Stages

1. This design. Done.
2. Frozen functions and a function-name index in `tarnik-ast`; the runtime
   build, manifest, cache and unit compiler for the unoptimized
   configuration; the Test262 executor in that configuration. Done.
3. The optimized passes on fragments: `function_tables::lower` and
   `call_arguments::lower` take the runtime tables' entries or length; string
   pools are named by value; numeric analysis sees frozen signatures. The
   executor in the shipping configuration; `compile --link runtime`. Done.
4. The CLI cache in a private user directory. Done.
5. Dynamic units for `Function()` and its siblings, indirect and direct
   eval. Done. Remaining: a static linker for `compile`; the `http` runtime
   variant; modules; realms.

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
