# Engines loaded on first use

Status: implemented for RegExp, the normalizer and Temporal on trunk
c1b5f83 (`src/engines.rs`). Lane `agent/lazy-engines`. The engine interface
below is stable.

## Problem

The separately compiled runtime (`docs/runtime-split.md`) carries every
embedded engine statically linked: the RegExp engine (`regress`,
`docs/regexp-engine.md`), the Unicode normalizer (ICU4X,
`docs/string-normalize.md`) and Temporal (`temporal_rs`, `docs/temporal.md`),
with Intl (ICU4X) to come. Every program that links against the runtime pays
for all of them whether it uses them or not: the runtime's native code grew
from 9.4 MB to 11.8 MB with Temporal, and every `run` start, which maps and
relocates that code, costs 6.8% more. The browser host runs pages from
cached compiled code and must keep memory as low as possible.

Whole-module `compile` output is not affected: it links an engine only when
the reachability analysis (`src/feature_use.rs`) cannot rule it out, and
stays self-contained. This design changes only the runtime that units link
against.

## Shape

Each engine becomes its own Wasm module, compiled and cached once like the
runtime, and instantiated into a program's store only when the program first
enters it.

```
 runtime instance                                  engine instance (on first use)
 ┌─────────────────────────────┐                   ┌──────────────────────────┐
 │ RegExp builtins (GC code)    │ writes/reads     │ regress (linear code)    │
 │   fs_regex_write_units ──────┼─────────────────►│ imports env.memory ──────┼─┐
 │ stub fs_regex_engine_exec    │                  │ exports fs_regex_exec … │ │
 │   call_indirect $fs_engines ─┼── slot k ───────►│                          │ │
 │ table $fs_engines (funcref)  │                  └──────────────────────────┘ │
 │   initially: trampoline k    │                                               │
 │ memory $fs_regex_memory (0p) ┼◄──────────────────────── same memory ─────────┘
 │ import ferroscript:engines/load                                             │
 └─────────────────────────────┘
```

### Engine modules

- Each engine crate is relinked with `-C link-arg=--import-memory`: the
  module imports `env.memory` instead of defining its memory. Its data
  segments stay active at the same addresses; its `__stack_pointer` and heap
  stay internal. The import's minimum is the engine's need (data plus shadow
  stack). The Temporal engine keeps its `ferroscript:temporal` host imports
  (time-zone data and clock).
- One build serves both linking modes. Static linking (`regex_engine::link`,
  used for whole modules and the REPL) maps the imported memory to the
  module's placeholder memory, as it maps Temporal's host imports to the
  runtime's own imports today, and gives the placeholder the import's limits.
- An engine's Wasm is embedded in the executable (as today). The host
  compiles it at most once per `wasmtime::Engine` and caches the native code
  next to the runtime's in the private cache (`src/runtime_cache.rs`,
  `runtime-engine-<name>-<wasm hash>-<engine compatibility hash>.cwasm`), so
  it shares the runtime-split lane's eviction, verification and, once it
  lands, its mapped (zero-copy) loading of native code.

### The runtime unit

Only when the runtime is built for units (`Partition::Runtime`), after every
pass and before printing (the function-table pass must run first: it requires
an empty table set):

- Each engine's placeholder memory stays a defined memory with 0 pages, and
  is exported as `fs-engine:<engine>:memory`. Its old marker exports are
  removed, so `regex_engine::link` leaves the runtime unchanged.
- One `funcref` table `$fs_engines` has a slot per engine entry point, and an
  immutable i32 global per entry point, exported as
  `fs-engine-slot:<engine>:<export>`, holds its slot. The table and the slot
  globals are exported (`fs-engine:table`).
- Every stub's body becomes `local.get …; i32.const slot; call_indirect
  $fs_engines (type $sig)`. `$sig` is a standalone (non-recursive) function
  type, so it is canonically equal to the engine function's type in the other
  module.
- The table starts filled with one trampoline per slot: `i32.const engine;
  call $fs_engine_load; i32.eqz if (call $fs_engine_unavailable engine) end;
  local.get …; i32.const slot; call_indirect …`. The first call loads the
  engine and re-dispatches; later calls go straight to the engine. There is
  no per-call check.
- `$fs_engine_load` is an import, `ferroscript:engines` `load (param i32)
  (result i32)`, declared only in the runtime unit: whole modules do not
  import it, so they still need nothing new from their host.
- `$fs_engine_unavailable` (runtime code) throws a TypeError naming the
  feature: "RegExp is not available in this host", and likewise for
  `String.prototype.normalize`, Temporal and Intl.

Units are unchanged: they never call an engine directly, only the runtime's
builtins through their imports.

### The host import

`ferroscript:engines/load(engine)` (`src/engines.rs`, registered by
`host::linker`, which every Wasmtime host uses):

1. Look up the engine by index in `regex_engine::ENGINES`. A host built
   without it returns 0: the runtime throws the TypeError above.
2. Get the compiled module: the per-engine in-process cache, then the file
   cache, then compilation (and a cache write).
3. From the calling instance (always the runtime, because only its
   trampolines call the import): the engine's memory export, the table and
   the slot globals.
4. Grow the memory to the engine import's minimum and instantiate the engine
   into the same store with a `Linker` that defines that memory and the
   engine's host functions (`Spec::host`; Temporal's `ferroscript:temporal`
   functions, which read the engine memory through the engine's own export
   of it).
5. Store each exported entry point in its slot, return 1.

A store loads an engine at most once; nothing crosses stores.
`FERROSCRIPT_ENGINES_DEBUG=1` prints each load and its time. Browser hosts
implement the same import with `WebAssembly.Instance` (synchronous) over a
module compiled ahead of time, typically from the browser's code cache, and
`WebAssembly.Table.prototype.set`.

### Adding an engine (the interface)

This is the contract the Intl lane (and any later engine) follows; static
linking, reachability, loading on first use and caching then need no
engine-specific code.

1. **Build** a `cdylib` crate for `wasm32-unknown-unknown`
   (`scripts/build-*.sh`) with `-C link-arg=--import-memory`: the module
   imports `env.memory` and defines none. It may also import host functions
   (any module and names); if those read engine memory from their caller,
   also pass `-C link-arg=--export-memory=<name>` and read that export, as
   Temporal's do (`ferroscript.temporal.memory`). No table or tag imports. A
   start function may only zero memory (wasm-ld's `.bss` clear under
   `--import-memory`); a linked engine's memory starts zeroed, so static
   linking drops it.
2. **Declare it in the runtime** (`vendor/jawsm/src/wasm.rs` or an install
   step): a placeholder memory `fs_<x>_memory` with 0 pages, exported as
   `fs-<x>:memory`, and one stub per entry point, exported as
   `fs-<x>:<engine export name>`, with exactly the engine export's signature
   and any dummy body. Entry points take and return numbers only (`i32`,
   `i64`, `f32`, `f64`; no references) and have at most one result. Runtime
   code reads and writes engine memory through the placeholder and enters
   the engine only through the stubs.
3. **Describe it** with a `Spec` in `src/regex_engine.rs` (name, module
   bytes, placeholder memory and stub prefix, and `host`: the function that
   registers its host imports on a `Linker`, if any) and append it to
   `ENGINES`. Its position is its engine number in `ferroscript:engines`
   `load`; never reorder the list.
4. **Name it for errors**: add its number to `fs_engine_unavailable`
   (`vendor/jawsm/src/wasm.rs`), for example "Intl is not available in this
   host"; numbers without a message get a generic one.
5. **Reachability** (whole modules only): a `may_use_<x>` analysis in
   `src/feature_use.rs` and a `link_engine` call in `src/backend.rs`, as for
   RegExp, the normalizer and Temporal.

The runtime unit then defers the engine automatically (`engines::defer`),
the host loads it with `engines::link_host`, and its native code is cached as
`runtime-engine-<name>-<hash>-<engine>.cwasm`.

## Costs

- Per call into an engine: one `call_indirect` through a `funcref` table
  (a bounds check and a signature check) instead of a direct call, and no
  cross-module inlining. Engine calls do real work (compile, match,
  normalize, parse), so this is negligible; measured below.
- Per program that never enters an engine: nothing but the runtime's
  trampolines and stubs, an exported table and an empty memory per engine
  (address space only).
- Per store on first use: instantiating a cached module (memory growth and
  data-segment copy: about 85 KB for RegExp) and filling its slots.
- Per process: deserializing (or mapping) the engine's native code once.

## Measurements

On trunk da60ece3 (RegExp and the normalizer; Temporal not yet merged),
with a private cache directory per binary, shared host:

| | da60ece3 | lazy engines | change |
| --- | ---: | ---: | ---: |
| Runtime unit, Wasm | 1,451,281 B | 1,095,246 B | −356,035 B |
| Runtime unit, native code (`.cwasm`) | 9,635,280 B | 8,798,928 B | −836,352 B (−8.7%) |
| `run print(1)`, warm cache: instructions | 262.04 M | 260.23 M | −0.7% |
| `run print(1)`, warm cache: task clock | 48.3–50.6 ms | 44.8–47.5 ms | about −5% |
| `run print(1)`: peak RSS | 84.1–85.0 MB | 83.7–83.9 MB | about −1 MB |

First use of an engine in a process (`run` of a script that calls it once):

| Engine | Cold cache: compile | Warm cache: load native code | Instantiate and fill slots |
| --- | ---: | ---: | ---: |
| RegExp (243 KB Wasm, 662 KB native) | 265–300 ms | 0.61–0.80 ms | 52–108 µs |
| Normalizer (123 KB Wasm, 192 KB native) | 49 ms | 0.38–0.67 ms | 81–115 µs |

Within a process (a Test262 batch), a later store pays only the
instantiation. Loading native code copies the file today; the runtime-split
lane's mapped loading will remove that copy.

Test262, shipping configuration, against the recorded trunk statuses:

| Selection | Units (lazy engines) | Whole modules (`FERROSCRIPT_UNITS=0`, static) |
| --- | --- | --- |
| Stratified sample (559 variants) | 555 pass, 0 regressed | identical to trunk's whole-module run |
| `built-ins/RegExp`, `String.prototype.{normalize,localeCompare}` (3,810) | 3,808 pass, 0 regressed | identical to trunk's whole-module run |

`js_regressions` (both configurations), the library tests (including
`engines::tests`, which run a unit with and without the host's engines) and
`tests/repl.rs` pass.

## Still to do

- Temporal: relink with `--import-memory`; `load` supplies its
  `ferroscript:temporal` imports from a per-engine linker (the same host
  functions the runtime imports).
- Intl: one more `Spec` and its unavailable message.
- Mapped loading of engine native code with the runtime-split lane's cache.
- Browser host: the same `load` over pre-compiled modules.
