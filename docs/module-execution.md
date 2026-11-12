# ES modules run as fast as classic scripts (2026-11-11)

Branch `agent/module-exec`, from main `3b31ba94`. The same code ran with twice
the instructions as an ES module as it did as a classic script (tooling-acorn,
one iteration: 7.62 G against 3.80 G, warm). The browser embedder runs page
modules, so this is its main path. Five causes, all specific to how module
units are compiled and run; none changes classic scripts.

## Causes and changes

1. **Read sites on the adapters** (`7d608e73`). `compile_dynamic_unit`
   (src/units.rs), the path of every module, eval and non-tiered dynamic
   script unit, placed the property read, method read and store sites after
   `lower_tables`. Scalar argument lowering moves each function's body into
   `fs_scalar_body_*` and leaves an adapter under its name, so
   `place_read_sites` found only the adapters: all 1,784 named reads and
   1,391 method reads of acorn's module unit stayed on the site-less
   `fs_read_named_property` and `fs_get_call_property`, and the call
   protocol, which recognizes cached method reads, formed no local or method
   calls. `finish_unit` and lazy batches already placed sites first. The
   sites are now placed before `lower_tables`.
2. **Relocated addresses** (`0ee54685`). A module unit is position
   independent (it is cached by its text, docs/tiered-modules-sizing.md), so
   source descriptor and cell addresses are relocated globals
   (`$fs_unit_source_N`, `$fs_unit_data_N`). The call protocol's creation
   and assigned-method patterns and late cleanup's `fs_new_function_at`
   fusion accepted only `i32.const`, so no module function was marked for
   direct calls. They now accept either (`call_protocol::address`).
3. **Global reads by scope walk** (`0ee54685`). The module wrapper had no
   global-resolution proof, so `Object`, `Math` and every other global was
   read with `get_variable` through the module Scope. Module code is strict
   and has no `with`: a reference to a name the module does not bind
   resolves in the global environment. `oxc_module` passes every bound name
   (all scopes, imports, `default`, `*import.meta*`, `*referrer*`) to
   `translate_oxc_module`, and other names read with `fs_global_get`, as in a
   classic script. Module units also get the global records and inline loop
   reads that `finish_unit` gives classic units.
4. **Module-scope bindings by name** (`0d5eace3`, `07305507`). The binding
   passes leave a module's top level (a generator whose environment the
   linker and namespace objects read by name, `fs_module_environment`) and
   every reference to its bindings name-keyed: about 290 instructions a
   read. Since module code is strict and has no `with`, nothing adds a
   binding between a reference and the binding it resolves to. Each
   `get_variable`, `fs_resolve_binding`, `fs_get_binding_reference` and
   `fs_put_binding_reference` in a module's functions now takes a 4-byte
   cell after the unit's sites (src/module_sites.rs) holding
   `(hops + 1) << 16 | slot`, as the interpreter's cached sites do
   (docs/variable-slots.md). Every use checks that the slot is inside the
   Scope and that its metadata names the binding. The hit is a unit-local
   function Wasmtime can inline; any miss tail-calls the runtime's entry
   (`dynamic::module_variable_sites`), which takes the by-name path and
   fills the cell. Kept on the by-name path: a binding still uninitialized
   (TDZ), a write to a `const` or import binding (flags bit 0), `typeof`,
   and reads that reached the global Scope (cell -1). An import binding's
   value is a `$ModuleImport`; a cached read follows it through the module
   runtime's scope read, with the exporter's TDZ. Bindings stay in Scope
   storage with their keys, so exports, the linker, namespaces and direct
   eval see what they did.
5. **Never-written bindings** (`46ac36f9`). A top-level binding that is
   never written (a `const` write throws and leaves it), never redeclared,
   not an import, and the only binding of its name in a module without
   direct eval holds one value once initialized (oxc's scoping, in
   src/oxc_module.rs: `WasmTranslator::module_constants`). Every reference
   of its name reads it, so its reads call a per-binding unit function
   that keeps the value in a unit global once a read returns one, and
   otherwise takes the cached site (TDZ included; `undefined` is read
   again). Each module record links its own instance of the unit, so the
   global is per record (checked with one text under two URLs). Module
   functions, classes and objects held in `const`s are the common case; the
   call protocol takes these reads as a direct call's callee.
6. **The CLI's entry program** (`6793c461`). `run main.mjs` compiled its
   entry program, which embeds the module's path and text, and parsed the
   module for early errors on every run: 69 M instructions for an empty
   module, about 125 M for acorn. The entry is now a cached program unit; a
   cached entry is one whose module already passed the check.

The unit format is unchanged; module cache keys include the executable's
build, so no cached unit of an earlier build is reused.

## Results

`perf stat -e instructions:u`, release CLI, median of three, one cache per
binary and workload; warm runs after a discarded compiling run; cold: the
runtime cached, the module text new (a fresh trailing comment). Load average
5–15 during these runs: instructions only.

| workload | main `3b31ba94` | this branch |
| --- | ---: | ---: |
| tooling-acorn-i1, module, warm | 7.620 G | 3.882 G |
| tooling-acorn-i1, classic, warm | 3.798 G | 3.803 G |
| app-vdom-i1, module, warm | 0.962 G | 0.569 G |
| app-vdom-i1, classic, warm | 0.556 G | 0.556 G |
| app-objects-i1, classic, warm | 0.341 G | 0.341 G |
| empty module, warm | 0.094 G | 0.026 G |
| tooling-acorn-i1, module, cold | 12.70 G | 14.15 G |
| tooling-acorn-i1, classic, cold | 13.21 G | 13.22 G |
| app-vdom-i1, module, cold | 2.20 G | 2.50 G |
| app-vdom-i1, classic, cold | 2.32 G | 2.32 G |

A bundle-shaped variant of app-vdom-i1 (its `__bench` IIFE unwrapped, so
the app's functions and state are module-scope bindings; the classic
script's are globals), warm: main 1.032 G as a module, 0.562 G classic;
fixes 1–3 0.712 G; with cached sites and the cached entry 0.596 G; with
unit-local hits 0.589 G; with never-written bindings 0.576 G (classic
0.562 G).

Classic rows move by the origin/main merge only. Cold module compiles cost
more (+11% acorn, +14% vdom): the module now gets the call protocol, inline
reads and global records classic units already had; acorn's cold module run
is 7% above its classic one.

Per operation in a function of the module, 10 M iterations, instructions
per iteration minus the empty loop (micro rows in the lane's scratch; the
last column is the same code in a classic IIFE, its bindings captures):

| operation | main | cached sites (5 not yet) | this branch | classic capture |
| --- | ---: | ---: | ---: | ---: |
| read a `let` never written | 299 | 92 | 45 | 114 |
| read an exported `let` never written | 300 | 89 | 45 | – |
| write a `let` | 420 | 190 | 190 | 187 |
| write an exported `let` | 418 | 191 | 191 | – |
| call a function | 611 | 229 | 175 | 174 |
| call an exported function | 607 | 212 | 160 | – |
| `obj.p`, `obj` a `const` | 385 | 130 | 76 | 148 |
| `obj.m(i)` | 679 | 307 | 253 | 342 |

Checks: `module_bindings_match_node` and `module_variable_sites_match_node`
(tests/cli.rs) run module graphs whose output node 24 printed: live
exports, a cycle's TDZ, namespaces, re-exports, default exports, direct
eval, globals from module code, `import.meta`, `import()`, top-level await,
TDZ reads and writes through cached sites, const and import writes, live
import reads, shadowing at several depths, generators, async functions,
reassigned callees, never-written `const`, `let` and `var` bindings read
before and after initialization, and one text under two URLs; compiled,
then from the module cache.

## What remains

- Written module bindings take the cached site (about 25 instructions
  inline); a classic capture is a slot load.
- Module bindings stay in the module Scope: a static slot (or a Wasm local
  for a binding no closure, export or eval sees) needs the binding passes to
  model the module generator's environment, which they leave as opaque and
  suspended.
- Importers read an exported binding through `$ModuleImport`, one
  `variablemap_get` on the exporter's environment per read.
- Eval, `Function` and non-tiered dynamic script units take fix 1 and 2 but
  not the global records and inline reads (often run once).
