# ES modules run as fast as classic scripts (2026-11-11)

Branch `agent/module-exec`, from main `3b31ba94`. The same code ran with twice
the instructions as an ES module as it did as a classic script (tooling-acorn,
one iteration: 7.62 G against 3.80 G, warm). The browser embedder runs page
modules, so this is its main path. Six causes, all specific to how module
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
   not a `var` or import, and the only binding of its name in a module without
   direct eval holds one value once initialized (oxc's scoping, in
   src/oxc_module.rs: `WasmTranslator::module_constants`). Every reference
   of its name reads it, so its reads call a per-binding unit function
   that keeps the value in a unit global once a read returns one, and
   otherwise takes the cached site (TDZ included; `undefined` is read
   again). Each module record links its own instance of the unit, so the
   global is per record (checked with one text under two URLs). Module
   functions and objects held in `const`s are the common case; the
   call protocol takes these reads as a direct call's callee.
6. **The CLI's entry program** (`6793c461`). `run main.mjs` compiled its
   entry program, which embeds the module's path and text, and parsed the
   module for early errors on every run: 69 M instructions for an empty
   module, about 125 M for acorn. The entry is now a cached program unit; a
   cached entry is one whose module already passed the check.

The unit format is unchanged; module cache keys include the executable's
build, so no cached unit of an earlier build is reused.

## Review of never-written bindings

Reviewed `46ac36f9` against the module runtime and oxc's mutation analysis.
Imports never qualify; writes anywhere in the exporting module exclude a
mutable binding, including writes after an await. Namespace objects and
re-exports still read the original Scope storage. A constant helper stores a
value only after a successful read, so a cycle's early read throws the
exporter's TDZ ReferenceError without filling the global. Cached objects
preserve identity and property mutations. A qualifying binding holding
`undefined` leaves the null sentinel empty and takes the site again.

Any syntactic direct eval in any catalog function excludes the whole module.
The added Node 24.16.0 checks (`d9412366`) exercise writes visible only in eval
text, both at top level and in a nested function; import and namespace reads
observe the new value. They also call an exporter's own never-written-binding
reader during a cycle's TDZ and again after initialization. Existing cases
cover live reassignment, re-exports, import.meta, top-level await, dynamic
import, and identical source under two URLs, on first and cached runs.

The review found and fixed a class-name aliasing bug (`47e624c7`). Oxc reuses
a class declaration's outer symbol for the inner immutable class name, which
is absent from the binding list. A static initializer could cache the inner
class value and let a function reading the outer binding bypass its TDZ.
The analysis now counts these implicit inner bindings too, excluding their
names from the per-module constant cache. The regression initializes a static
field with the inner name, calls an outer reader during initialization
(ReferenceError), and checks identity after initialization. Node and Offscript
previously printed `ReferenceError true` and `bad true` for the reproducer.

A second fix (`1ac1a773`) excludes `var` declarations. A single initializer
inside a top-level loop, or a `for-in`/`for-of` declaration, can initialize the
same hoisted binding repeatedly without any write reference in oxc's mutation
analysis. The previous cache returned `0,0,0` for a loop whose initializer
should produce `0,1,2`. These bindings now use the existing cached-slot path;
the Node-checked regression covers both an initializer in a loop body and a
`for-of` binding. Eligible module-level lexical and function declarations
initialize once; mutable assignments and direct eval still exclude them.

The cache record magic, metadata tuple, and relocation format did not change:
the added globals and helpers are ordinary Wasm inside the unit. Its existing
version tags therefore remain valid; executable-build identity prevents an
earlier compiler's generated code from being reused. URL-independent compiled
units still link a separate Wasm instance for each module record.

A hit performs a global load and null check, without allocation, conversion,
copying, or a host crossing. One generated helper and one mutable anyref global
are added per qualifying binding actually read; existing per-read site cells
remain four bytes. Vendored Wasmtime's `VMGlobalDefinition` reserves 16 bytes
per defined global, plus native-code and GC-root bookkeeping. The extra roots
hold values already owned by the module Scope and live with the module
instance. The compiled-unit reuse cache remains bounded at 256 entries and
64 MiB of unit data/Wasm; native code retained per entry is not included in
that byte limit. This is an instruction reduction, not a claim of lower
resident memory.

## Results

`perf stat -e instructions:u`, release CLI, median of three, one private
0700 cache per binary and workload; warm samples follow a discarded compiling
run. Cold samples are the first run of new module text (fresh trailing
comments) after the runtime and fixed loader setup are cached. The part-2
column records the earlier measurements (load average 5–15).

The final selection ran on `1ac1a773`, before the requested upstream merge.
The Acorn and VDOM input bytes match the earlier drivers exactly. The release
CLI was built through `scripts/agent-cargo.sh rustc --release --locked --offline
--features test262-cache --target-dir target-release --bin offscript`, holding
a host-wide build slot and a 4 GiB build scope. (`agent-cargo.sh build` fixes
`--profile test262`; its `rustc` passthrough permits the release profile.) No
`CARGO_TARGET_DIR` or `RUSTC_WRAPPER` override was used. Each benchmark command
ran inside an 8 GiB, no-swap systemd scope with a timeout; perf commands were
pinned to CPU 4. Final one-minute load averages ranged from 24.60 to 1.92;
`uptime` at the start reported **24.60, 21.61, 20.00**, and at the end
**1.92, 10.94, 15.98**. The host was busy during the selection, so no wall
benchmark times are reported. Workload digests and micro outputs matched.

| workload | main `3b31ba94` | part 2, recorded | part 3, checked `1ac1a773` |
| --- | ---: | ---: | ---: |
| tooling-acorn-i1, module, warm | 7.620 G | 3.882 G | 3.891 G |
| tooling-acorn-i1, classic, warm | 3.798 G | 3.803 G | 3.803 G |
| app-vdom-i1, module, warm | 0.962 G | 0.569 G | 0.570 G |
| app-vdom-i1, classic, warm | 0.556 G | 0.556 G | 0.556 G |
| app-objects-i1, classic, warm | 0.341 G | 0.341 G | not rerun |
| empty module, warm | 0.094 G | 0.026 G | not rerun |
| tooling-acorn-i1, module, cold | 12.70 G | 14.15 G | 13.945 G |
| tooling-acorn-i1, classic, cold | 13.21 G | 13.22 G | not rerun |
| app-vdom-i1, module, cold | 2.20 G | 2.50 G | 2.406 G |
| app-vdom-i1, classic, cold | 2.32 G | 2.32 G | not rerun |

The final warm module counts are within 0.3% of the recorded part-2 numbers;
classic counts are unchanged at the displayed precision. Both bundles put
hot bindings inside IIFEs and add **zero** constant globals, so part 3 is not
expected to improve their hot paths. Module-text-cold counts were 1.4% lower
for Acorn and 3.8% lower for VDOM than recorded part 2; these are cross-build
observations, not an isolated attribution to the constant optimization.

An earlier, not remeasured bundle-shaped variant of app-vdom-i1 (its `__bench` IIFE unwrapped, so
the app's functions and state are module-scope bindings; the classic
script's are globals), warm: main 1.032 G as a module, 0.562 G classic;
fixes 1–3 0.712 G; with cached sites and the cached entry 0.596 G; with
unit-local hits 0.589 G; with never-written bindings 0.576 G (classic
0.562 G).

Cold module compiles still cost more than the original main: about 10%
for both workloads. The module now gets the call protocol, inline reads and
global records classic units already had.

Per operation in a function of the module, 10 M iterations, instructions
per iteration minus the arithmetic-only baseline. The original drivers were
recovered and rerun: twenty calls of `run(500000)`, each with a `let s = 0`
accumulator and `for (let i = 0; i < n; i++)`; the baseline body is `s += i`.
The final module and classic-capture columns below are fresh medians of three;
main and part 2 remain the recorded comparisons. The first reconstruction of
the micro drivers used different bodies and is excluded from these results.

| operation | main | part 2, recorded | part 3, checked | classic capture, checked |
| --- | ---: | ---: | ---: | ---: |
| read a `let` never written | 299 | 92 | 45 | 114 |
| read an exported `let` never written | 300 | 89 | 45 | – |
| write a `let` | 420 | 190 | 190 | 187 |
| write an exported `let` | 418 | 191 | 191 | – |
| call a function | 611 | 229 | 175 | 174 |
| call an exported function | 607 | 212 | 160 | – |
| `obj.p`, `obj` a `const` | 385 | 130 | 76 | 148 |
| `obj.m(i)` | 679 | 307 | 253 | 342 |

The shared declarations are `let a = 1`, `export let xa = 1`,
`function g(v) { return v + 1; }`, its exported counterpart `xg`, and
`const obj = { p: 1, m(v) { return v + 1; } }`. Operation bodies are
`s += a`, `s += xa`, `a = i; s += i`, `xa = i; s += i`, `s += g(i)`,
`s += xg(i)`, `s += obj.p`, and `s += obj.m(i)`, respectively. Each driver
sums the twenty returns and prints the result. Classic-capture drivers remove
`export` and wrap the declarations and driver in an IIFE; the original classic
arithmetic baseline is unwrapped. All printed totals were checked.

Generated-unit sizes were also inspected against the retained part-2 cache
records of these same sources:

| unit | Wasm bytes, part 2 → final | serialized native bytes, part 2 → final | added constant globals |
| --- | ---: | ---: | ---: |
| Acorn module | 865,700 → 865,700 | 2,642,136 → 2,642,136 | 0 |
| VDOM module | 148,929 → 148,929 | 492,352 → 492,352 | 0 |
| micro read | 10,899 → 10,994 | 44,792 → 44,912 | 1 |
| micro call | 11,443 → 11,537 | 45,360 → 45,472 | 1 |
| micro property | 11,413 → 11,511 | 45,112 → 45,232 | 1 |
| micro method | 11,621 → 11,719 | 45,512 → 45,632 | 1 |

Each of these micro units adds one helper with a 30-byte Wasm code body and
16 bytes of global value storage, plus the root/instance overhead described
above. Serialized native sizes are file sizes, not resident memory. No
before/after RSS or retained-heap comparison was made.

## Final checks

`module_bindings_match_node` and `module_variable_sites_match_node`
(`tests/cli.rs`) cover the semantics described above. Both expanded module
graphs were independently run with Node 24.16.0 at
`/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node` and
matched the expected output. The CLI tests then checked first and cached runs.

All checks below used foreground commands, separate log files, a 24 GiB
no-swap systemd scope, and a generous timeout. Builds used only
`agent-cargo.sh`; no Test262 selection was run.

| check | commit | result |
| --- | --- | --- |
| `test --test js_regressions` | `1ac1a773` | 752 passed (unoptimized default) |
| `test --lib` | `1ac1a773` | 502 passed, 23 ignored |
| `test --test cli` | `1ac1a773` | 21 passed |
| threshold 2, encoding checks, ignored `tier0_js_corpus` | `1ac1a773` | 1,504 cases, 128,141 interpreter entries, 7,913 compilations, zero failures |
| `python3 scripts/agents.py check --path .` | `1ac1a773` | passed |
| release CLI rebuild | `3dbbdb20` | passed |
| `test --test cli`, after merge | `3dbbdb20` | 21 passed |
| `test --lib`, after merge | `3dbbdb20` | 503 passed, 23 ignored |
| `python3 scripts/agents.py check --path .`, after merge | `3dbbdb20` | passed |

The full corpus finished within the 3,000-second timeout (789 seconds).
Earlier corpus attempts were explicitly stopped by exact PID when the two
correctness bugs were found; those partial runs are not counted as passes.
The class fix's first build exposed a private-field access, corrected before
the successful checks. Both `legacy_adapter_modules_keep_working` and
`module_scripts_run_through_the_hosts_loader` passed in the library target.
`git fetch origin; git merge origin/main` merged upstream `9f80384f` cleanly
as `3dbbdb20`. The merged release CLI was rebuilt, and both CLI and library
targets passed; both browser embedder module tests passed again. Upstream adds
allocator and Wasmtime changes, so the performance tables remain explicitly
pre-merge measurements of `1ac1a773`. JavaScript regressions and the full
threshold corpus were not repeated after that merge. Test262 and the full
performance gate were not run, and no branch was pushed.

Logs, source copies, raw counters, cache records, and build details remain in
this worktree's ignored `target/module-final/` directory.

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
