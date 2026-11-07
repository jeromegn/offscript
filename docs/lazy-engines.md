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

Each engine becomes its own Wasm module, with a cached native artifact like
its runtime, and is instantiated into a program's store only on first use.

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
  shares its compiled module between active stores and caches native code
  next to the runtime's in the private cache (`src/runtime_cache.rs`,
  `runtime-engine-<name>-p<path>-b<build>-<SHA-256 of its Wasm>-<engine
  compatibility hash>.cwasm`, `units::cached_engine_module`), so it shares
  the runtime's eviction, verification, retirement with older builds and
  mapped (zero-copy) loading of native code (docs/lazy-compilation.md).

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
  call $fs_engine_load; i32.eqz if (call $fs_engine_unavailable_<engine>) end;
  local.get …; i32.const slot; call_indirect …` (the unavailable function is
  per engine). The first call loads the
  engine and re-dispatches; later calls go straight to the engine. There is
  no per-call check.
- `$fs_engine_load` is an import, `ferroscript:engines` `load (param i32)
  (result i32)`, declared only in the runtime unit: whole modules do not
  import it, so they still need nothing new from their host.
- `$fs_engine_unavailable_<engine>` throws a TypeError naming the feature
  (`Spec::feature`): "RegExp is not available in this host", and likewise
  for `String.prototype.normalize` and Temporal. It builds the message from
  code units, so the runtime's data stays as its manifest recorded it, and
  it exists only in the runtime unit: whole modules are byte-identical to
  before when they link no engine.

Units are unchanged: they never call an engine directly, only the runtime's
builtins through their imports.

### The host import

`ferroscript:engines/load(engine)` (`src/engines.rs`, registered by
`host::linker`, which every Wasmtime host uses):

1. Look up the engine by index in `regex_engine::ENGINES`. A host built
   without it returns 0: the runtime throws the TypeError above.
2. Get the compiled module: a live module in the per-engine in-process cache,
   then the file cache, then compilation (and a cache write). Reloadable modules
   have weak cache references: the last store releases their code and metadata.
   Without a usable disk artifact, keep the bounded strong cache to avoid
   recompiling optional engines for every sequential realm.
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
3. **Describe it** with a `Spec` in `src/regex_engine.rs`: name, module
   bytes, placeholder memory and stub prefix, `feature` (what a host without
   the engine reports: "<feature> is not available in this host", a
   TypeError) and `host` (the function that registers its host imports on a
   `Linker`, if any). Append it to `ENGINES`. Its position is its engine
   number in `ferroscript:engines` `load`; never reorder the list.
4. **Reachability** (whole modules only): a `may_use_<x>` analysis in
   `src/feature_use.rs` and a `link_engine` call in `src/backend.rs`, as for
   RegExp, the normalizer and Temporal.

The runtime unit then defers the engine automatically (`engines::defer`),
the host loads it with `engines::link_host`, and its native code is cached as
`runtime-engine-<name>-p<path>-b<build>-<hash>-<engine>.cwasm`.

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
- With overlapping stores: one shared native module per engine.
- After the last store releases a reloadable module: a later store maps and
  decodes its native artifact again. Cacheless modules retain bounded reuse.

## Measurements

Trunk c1b5f83 (RegExp, the normalizer and Temporal statically linked into the
runtime unit) against this branch, each binary with its own private cache
directory, on a shared host:

| | c1b5f83 | lazy engines | change |
| --- | ---: | ---: | ---: |
| Runtime unit, Wasm | 1,936,159 B | 1,280,792 B | −655,367 B |
| Runtime unit, native code (`.cwasm`) | 12,080,296 B | 10,263,024 B | −1,817,272 B (−15.0%) |
| `run print(1)`, warm cache: instructions | 279.8 M | 276.0 M | −1.4% |
| `run print(1)`, warm cache: task clock | 57.9–75.3 ms | 49.8–57.3 ms | about −14% |
| `run print(1)`: peak RSS | 88.5–88.6 MB | 84.9–86.3 MB | −2.3 to −3.7 MB |
| Whole-module `compile print(1)` | 907,505 B | 907,505 B | byte-identical |
| Whole module with one engine linked | — | — | +16 B |

The engines' native code is now in three files, loaded only by programs that
use them: RegExp 661,640 B, the normalizer 192,200 B and Temporal 986,112 B.
The rest of the runtime's growth with Temporal is its JavaScript prelude
(`src/temporal.js`), which is runtime code, not an engine.

First use of an engine in a process (`run` of a script that calls it once,
`FERROSCRIPT_ENGINES_DEBUG=1`):

| Engine | Compile, cold cache (once) | Load native code, warm cache | Instantiate and fill slots |
| --- | ---: | ---: | ---: |
| RegExp (243 KB Wasm) | 263 ms | 0.80–0.84 ms | 89–98 µs |
| Normalizer (123 KB Wasm) | 43 ms | 0.32–0.41 ms | 69–89 µs |
| Temporal (295 KB Wasm) | 413 ms | 0.93–0.96 ms | 46–49 µs |

These historical numbers predate mapped native loading and weak module
caching. A current later store shares a module while another store owns it;
otherwise it maps the verified native artifact again. This trades a native
reload on sequential realms for releasing idle code and metadata. See
[mem-retained.md](mem-retained.md) for current measurements.

Zoo workloads in deterministic mode (fixed iterations), `run` with units,
instructions (measured on da60ece3 with RegExp and the normalizer deferred;
the workloads use no engine): richards, deltablue, navier-stokes and splay
within ±0.001%, raytrace +0.003%, crypto +0.03%. Their whole-module output is
unchanged.

Test262, shipping configuration:

| Selection | Units (lazy engines), vs recorded trunk statuses | Whole modules (`FERROSCRIPT_UNITS=0`), vs c1b5f83 whole |
| --- | --- | --- |
| Stratified sample (559 variants) | 557 pass, 0 regressed | 515 pass, identical |
| `built-ins/RegExp`, `built-ins/Temporal`, `String.prototype.{normalize,localeCompare}` (13,000) | 12,994 pass, 0 regressed | (below) |

`js_regressions` (both configurations), the library tests (including
`engines::tests`, which run a unit with and without the host's engines) and
`tests/repl.rs` pass.

## Still to do

- Intl: one more `Spec` (agent/intl).
- Mapped loading of engine native code with the runtime-split lane's cache.
- Browser host: the same `load` over pre-compiled modules.
