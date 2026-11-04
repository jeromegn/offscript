# Cold compile time of big scripts

Lane: compile-time. Goal: compile big page scripts (YouTube's `base.js`,
2.6 MB) faster and in less memory, both our JavaScript-to-Wasm compile and
Wasmtime's Wasm-to-native compile, as Bowser runs them: page scripts run on
QuickJS first, Ferroscript compiles them in the background, and later visits
load the cached native code.

Measurements: Ryzen 9 7950X shared with other agents (load 40-45 on 32
CPUs), release builds (`cargo build --release`, thin LTO, jemalloc).
Instructions are `perf stat -e instructions:u` of the whole process and are
the primary metric; CPU and wall times are noisy on this host. "Before" is
`857e7824`. Scripts are the benchmark lane's assembled workloads
(`page-youtube-base`: DOM shim + `base.js`; `page-youtube-all`: the watch
page's scripts; `octane-mandreel`, 5 MB; `tooling-typescript-transpile`,
9.2 MB).

## What Bowser runs

- **Frontend**: `ferroscript::browser::page::compile_eager` /
  `embedding::compile_script_snapshot` in a worker process, with
  `FERROSCRIPT_COMPILER_THREADS` and `RAYON_NUM_THREADS` set to the worker's
  thread budget (up to 8), glibc malloc (`MALLOC_ARENA_MAX`), not jemalloc.
- **Native**: `wasm_compiler::page_compiler`, the engine every page unit is
  compiled with: `consume_fuel(true)`, `epoch_interruption(true)`, GC with
  the copying collector, exceptions, parallel compilation, host entries for
  exports only, and the **quick tier** (`OptLevel::None`, backtracking
  allocator, no inlining) through `units::quick_module` for page units.
  The runtime is compiled at full optimization once and cached.

The CLI's `run` compiles program units at full optimization with
Wasmtime's module-wide inlining and without fuel or epochs, so its
"Wasmtime compile" phase (13.5 s for `base.js` at `857e7824`) is not what
Bowser pays. `examples/native_probe.rs` compiles a unit exactly as Bowser's
page engine does (or as the CLI does, `PROBE_CONFIG=cli`) and reports CPU,
peak RSS, native size, per-function compile times by body size
(`PROBE_FUNCS=N`, `PROBE_ROWS=file`), an operator and callee histogram
(`PROBE_DUMP=ops`), function names (`PROBE_DUMP=names`), probe ids of a
probed unit (`PROBE_DUMP=probes`) and CLIF (`PROBE_CLIF=dir`).

## Results

Our compile (`compile --link runtime`, warm runtime cache, one CPU) and
Wasmtime's compile of the resulting unit with Bowser's settings (one
thread, so that instruction counts are exact):

| Workload | Our compile: instructions | CPU s | peak MiB | Wasm | Wasmtime (Bowser): instructions | native | native peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `page-youtube-base` before | 64.9 G | 8.1 | 825 | 12.43 MB | 179.4 G | 84.5 MB (6.8x) | 740 |
| after | 55.1 G (-15.0%) | 6.8 | 832 | same bytes | 148.1 G (-17.4%) | 79.4 MB (-6.0%) | 720 |
| `page-youtube-all` before | 66.4 G | 8.4 | 871 | 14.38 MB | 184.6 G | 88.3 MB | 752 |
| after | 56.5 G (-15.0%) | 7.0 | 859 | same bytes | 153.0 G (-17.1%) | 83.1 MB (-5.9%) | 736 |
| `octane-mandreel` before | 116.8 G | 13.3 | 1,333 | 17.87 MB | 232.2 G | 111.2 MB | 862 |
| after | 101.4 G (-13.2%) | 11.3 | 1,267 | same bytes | 187.0 G (-19.4%) | 100.8 MB (-9.4%) | 793 |
| `tooling-typescript-transpile` before | 66.6 G | 10.9 | 952 | 15.12 MB | 816.7 G | 120.2 MB | 1,878 |
| after | 59.2 G (-11.1%) | 7.9 | 974 | 15.28 MB | 206.3 G (-74.7%) | 103.9 MB (-13.5%) | 983 |

On two CPUs, Wasmtime's compile of `base.js` took 20.7-24.1 s of CPU and
11.4-15.1 s wall before and 16.9 s and 9.1 s after (noisy host; Bowser's
worker uses up to eight threads). "After" is `d387f58b`, before the merge of
`test262/trunk`, except TypeScript's row, which includes change 6
(`6deb06d5`). The Zoo merge gate (`scripts/perf-gate.py`, whole-module
compiles at full optimization): compile instructions -13.3% to -13.8%,
Wasm bytes and workload instructions unchanged.

Our output is byte-identical for every workload but TypeScript (arrow
splitting, below); Wasmtime's output is byte-identical except for the
store-context change, which only applies to the quick tier.

`base.js` phases (ms, one CPU, a single run each):

| Phase | before | after |
| --- | ---: | ---: |
| parse | 737 | 565 |
| lower | 473 | 473 |
| lexical locals and bindings | 730 | 712 |
| numeric locals | 1,607 | 1,393 |
| string lengths | 150 | 60 |
| all passes | 3,210 | 2,892 |
| configuration | 151 | 54 |
| function tables | 333 | 141 |
| scalar call arguments | 331 | 172 |
| names, sources, tables | 1,566 | 861 |
| encode | 1,140 | 1,098 |
| compile unit | 7,855 | 6,614 |

## Changes

1. **Scanning instructions by reference** (`InstructionsCursor::next_with`).
   `next` clones every instruction it visits, allocating its names; the six
   hottest scanning passes (function tables, scalar-argument reads, string
   constructors, property sites, configuration constants, function sources)
   now borrow. Property sites also compared each instruction with three
   newly allocated call instructions. 8.6% of the compile was cloning
   instructions in `current_instruction`.
2. **Hashing**: wast's identifier namespaces, the runtime arity map,
   WatModule's function names and every function's locals
   (`tarnik_ast::Locals`) hashed with SipHash on every lookup; they now
   use foldhash or an FxHash-style hasher. None is iterated in hash order.
3. **Numeric locals** runs about five analysis rounds per function before
   rewriting; each round assembled its whole output, which was dropped. It
   no longer does (-4.0%).
4. **cranelift-frontend, vendored** (`vendor/cranelift-frontend/FERROSCRIPT.md`).
   The safepoint spiller, which finds the GC references live across each
   call, was 14.5% of Wasmtime's compile of `base.js` and 48% of
   TypeScript's: it hashed values with SipHash, rebuilt its per-block sets
   for every function, and its LIFO worklist re-propagated each loop's
   values around the loop separately (TypeScript's 1 MB function: 10,623
   blocks, 1.6 M block visits). Live sets are now sorted vectors merged by
   union, the walked block keeps a bit per value, and the fixed point sweeps
   blocks in post-order. The least fixed point does not depend on the order:
   native code is byte-identical.
5. **The store context, once per function, at the quick tier**
   (`vendor/wasmtime-internal-cranelift`, `get_vmstore_context_ptr`).
   Fuel saves and reloads around every call, epoch checks and GC heap
   accesses each reloaded `*mut VMStoreContext` from the vmctx; optimized
   code merges those loads, but at `OptLevel::None` each stayed: 1.5 M of
   the 14.4 M CLIF instructions of `base.js`. Functions compiled without
   optimization now load it once at the top of the entry block. Native code
   -6%, compile instructions -10%, and the quick tier's own code with fuel
   runs 1-9% fewer instructions on the Zoo (table below).
6. **Arrow function bodies are split** like ordinary ones
   (`function_splitting`): bundlers wrap libraries in `((module) => {...})`,
   and TypeScript's stayed one 1 MB Wasm function whose compile took 4.3 s
   on one thread (21.6 s before change 4) and 1.9 GB of peak memory.
   `tests/js/large-arrow-split.js` covers this, arguments, new.target,
   hoisting, TDZ, early returns, labels and closures across chunks.

## Profile findings

### Our compile (`base.js`, 6.6 s after)

No single pass dominates: numeric locals 21% (analysis rounds and their
`BTreeSet<String>` lookups, instruction clones for its producer groups),
encode 17% (converting trees, wast name resolution), lexical locals 11%,
parse 9%, lower 7%, generators 4%, call protocol 4%. Allocation (jemalloc)
and `memmove`/`memcmp` together are about 15% across passes: string names
in every instruction are cloned and compared everywhere. The remaining
large lever is structural: interned names or a borrowing iteration API for
every pass, as the cursor change did for six.

### Wasmtime/Cranelift (Bowser settings, `base.js`, 15.9 s thread time)

- Translation 27% (of which the safepoint spiller 14.5%, before change 4),
  register allocation 39%, lowering 8%, emission 7%, unreachable code and
  constant phis 2%.
- **Per function**: no superlinear function in `base.js` (largest 116 KB,
  2.0 us/byte); cost is about 2 us per byte at every size, and 2.7 us/byte
  below 256 bytes, where 29,817 of 36,224 functions sit (35% of the time).
  14,068 of them are scalar-call adapters (one per JS function: read up to
  four arguments, `call_indirect` the scalar body at a constant index)
  costing about 160 us each. TypeScript had one superlinear function (the
  1 MB wrapper: 21 us/byte, 52% of its compile); after changes 4 and 6 its
  largest function is 264 KB at 2.0 us/byte.
- **Why native code is 6.4x the Wasm** (SpiderMonkey's 6.8 MB non-GC Wasm:
  3.8x): call density and GC references. CLIF counts below are from before
  change 5. 13.9% of our operators are calls
  (SpiderMonkey: 1.9%), 96% of them to imported runtime functions
  (`fs_read_named_property_at` 62 k, `fs_read_method_at` 37 k,
  `cast_ref_to_i32_bool` 25 k, `fs_call_scalar1`/`enter`/`leave`, ...).
  Each call to an import loads the callee and its vmctx, saves and reloads
  fuel, and spills and reloads every GC reference live across it (the
  copying collector moves objects): of 14.4 M CLIF instructions, 1.27 M
  `stack_addr`, 1.27 M reloads and 0.94 M spill stores are safepoint
  traffic, 1.5 M were store-context reloads (removed by change 5), 1.4 M `iconst` +
  1.4 M `iadd` mostly fuel counting and address arithmetic, 0.47 M
  `uextend` of 32-bit GC references for field addresses.

### (a) Throughput against a non-GC module

| Module (Bowser settings) | Wasm | operators | instructions per operator | Wasm per CPU s | native / Wasm | native per operator |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| SpiderMonkey (`bowser/assets/js/spidermonkey.wasm`) | 6.83 MB | 3.03 M | 20 k | 1.18 MB/s | 3.8x | 8.6 B |
| QuickJS (`quickjs.wasm`) | 1.30 MB | 0.43 M | 19 k | 1.75 MB/s | 3.0x | 9.1 B |
| `base.js` unit, before | 12.43 MB | 3.57 M | 50 k | 0.82 MB/s | 6.8x | 23.7 B |
| `base.js` unit, after | 12.43 MB | 3.57 M | 41 k | 0.95 MB/s | 6.4x | 22.2 B |

Per byte our Wasm is only 1.2-1.3x as expensive (a third of our bytes are
data, names and short operators); per operator it is 2.1x as expensive and
yields 2.6x the native code, for the reasons above. Without fuel and epoch
checks `base.js` compiles in 118 G instructions to 65 MB (5.3x).

### (c) Cold code

`FERROSCRIPT_PROBE_FUNCTIONS` on `page-youtube-base`: 173 of 14,513
function bodies run (1.2%). Mapping each Wasm function of the probed unit to
its probe (`PROBE_DUMP=probes`, adapters through their scalar bodies'
names): functions that never run are at least 74% of the Wasm code bytes
and 75.7% of Wasmtime's compile time (12.9 of 17.0 s thread time); those
that run are 0.8% of the bytes and 0.8% of the time; 24% could not be
attributed (top-level chunks, which run, and the pieces of async functions
and generators, which mostly do not). Our own passes are per-function and
roughly proportional to code size, so about three quarters of every
per-function phase (5.0 of 6.6 s) is likely spent on code that does not run
during the page load; parse and lowering cover all of it as well.

### (d) Parallelism of our compile

Of `base.js`'s 6.7 s on one thread, 5.05 s (75%) are per-function passes
that could run on detached function bodies with immutable module facts
(numeric and lexical locals, generators, constant pools' scans, string
lengths, function tables, call arguments, direct calls, global records,
splitting, late cleanup, landing pads, encoding) and 1.69 s are sequential
today (read, parse 0.57, lower 0.47, environment analysis, call-protocol
facts, configuration, declarations). Amdahl with perfect scaling: 4.2 s on
2 cores, 3.0 s on 4, 2.3 s on 8 (2.9x); 1.9 s on 8 if lowering were per
function too. Today only numeric locals and encoding use
`FERROSCRIPT_COMPILER_THREADS` (Bowser sets it): 8 threads take `base.js`
from 6.8 s to 5.45 s wall and add about 100 MiB of peak memory. Wasmtime's
compile is per function already; its serial tail is the largest function
(TypeScript's: 4.3 s before change 6).

## Options that trade run time for compile time (not defaults)

Wasmtime's compile of the `base.js` unit by Cranelift setting (one thread):

| Setting | instructions | CPU s | native | peak MiB |
| --- | ---: | ---: | ---: | ---: |
| Bowser: none, backtracking, fuel, epoch | 148.1 G | 17.2 | 79.4 MB | 712 |
| none, backtracking, no fuel/epoch | 118.1 G (-20%) | 12.6 | 65.3 MB | 652 |
| speed, backtracking, fuel, epoch | 179.0 G (+21%) | 19.6 | 72.5 MB | 685 |
| none, single-pass, fuel, epoch | 104.9 G (-29%) | 10.6 | 123.2 MB | 770 |
| none, single-pass, no fuel/epoch | 82.5 G (-44%) | 8.4 | 93.2 MB | 671 |
| CLI: speed, inlining, no fuel | 148.0 G | 16.8 | 61.7 MB | 941 |
| speed, no inlining, no fuel | 134.7 G | 14.4 | 58.4 MB | 610 |

Mandreel: 187.0 G Bowser; 143.5 G without fuel/epoch; 210.5 G at speed;
121.0 G single-pass; 90.1 G single-pass without fuel; 154.0 G CLI.

Run time of the code each tier produces, Zoo steady state (instructions of
N iterations minus 0; the runtime is always compiled at full optimization,
and with fuel when the engine meters):

| Tier | crypto | deltablue | navier-stokes | raytrace | richards | splay |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| full (speed, inlining) | 5.62 G | 15.44 G | 10.26 G | 13.19 G | 12.13 G | 14.47 G |
| full + fuel | 9.24 G (+64%) | 20.81 G (+35%) | 13.98 G (+36%) | 18.02 G (+37%) | 16.20 G (+34%) | 19.48 G (+35%) |
| quick: speed, no inlining | 8.94 G (+59%) | 16.52 G (+7%) | 11.86 G (+16%) | 14.26 G (+8%) | 13.20 G (+9%) | 15.20 G (+5%) |
| quick: none (Bowser's tier) | 9.04 G (+61%) | 16.67 G (+8%) | 12.34 G (+20%) | 14.32 G (+9%) | 13.28 G (+9%) | 15.42 G (+7%) |
| quick: none, single-pass | 10.30 G (+83%) | 17.75 G (+15%) | 13.85 G (+35%) | 14.87 G (+13%) | 14.39 G (+19%) | 15.78 G (+9%) |
| quick: none + fuel (Bowser) | 12.36 G (+120%) | 22.03 G (+43%) | 15.09 G (+47%) | 19.37 G (+47%) | 17.14 G (+41%) | 20.35 G (+41%) |
| quick: none + fuel, `857e7824` | 13.36 G (+138%) | 22.70 G (+47%) | 16.52 G (+61%) | 19.52 G (+48%) | 18.04 G (+49%) | 20.68 G (+43%) |

The quick-tier rows compile on every run (`FERROSCRIPT_QUICK_UNITS=1`) and
subtract a run that compiles too; repeated runs of the same row differed by
up to 4%. `page-youtube-base`'s top level (the `run` phase, cached, best of
three) takes 14.2 ms at full optimization, 13.2-14.3 ms at the quick tier,
16.0 ms quick with fuel and 20.2 ms full with fuel: the page is all compile.

Readings for a tiering design:

- **Fuel is the most expensive setting in Bowser's configuration**: with
  epoch checks, 20% of the Wasmtime compile instructions and 18% of the
  native code of `base.js` (epochs alone are about 3% of the code), and
  22-37% more instructions in the code it runs at the quick tier (34-64% at
  full optimization), the runtime included. Bowser uses it for budgets and
  profiling; epoch interruption bounds run time as well.
- Optimization level is nearly free at run time without inlining (speed vs
  none: 0-4%) and costs 21% more compile instructions with fuel (Cranelift's
  egraph); none is the right first tier. Inlining is what the full tier
  buys (crypto 59% fewer instructions, the rest 5-16%), at 941 MiB peak
  for `base.js` (the inliner keeps every function's IR).
- The single-pass allocator saves 29-30% of compile instructions (with or
  without fuel) for 43-55% more native code and 2-14% more run time
  instructions than the quick tier; Wasmtime does not support it for
  untrusted code.
- A cheap first tier followed by background recompilation of what runs hot
  would compile the 1.2% of functions that run during load; the other 75%
  of compile time goes to code that never runs (above).

Our own optional passes (`JavascriptOptions::UNOPTIMIZED`) were not
measured as a tier: the runtime is built and cached per option set, so the
CLI cannot compile a unit without them against the optimized runtime. Their
share of `base.js`'s compile is known from the phases: numeric locals
1.39 s, lexical locals and bindings 0.71 s (part of it required), constant
pools 0.27 s, function tables, call arguments and call protocol 0.6 s, of
6.6 s. A unit-only option set would be needed to measure their run time
effect.

## What is left

In expected order of benefit for Bowser's background compile:

1. Fuel (above): a Bowser decision. Without fuel and epochs the same unit
   compiles in 20% fewer instructions, and without fuel its code runs
   18-27% fewer instructions.
2. Cold code: 75% of both compiles is code that does not run at load.
3. Call density: one runtime import call per property read, method read,
   boolean test and scalar call; each costs fuel saves, two loads and GC
   spills. Inline fast paths for the commonest (as `install_site_paths`
   does inside the runtime) would shrink both compiles and run time, and
   need runtime measurements per site.
4. Per-function adapters: 14,068 small functions at about 160 us each
   (2.2 s of thread time); one shared adapter per arity with the scalar
   entry's index in the function object would remove them.
5. Our passes: strings in every instruction (clones, comparisons and
   allocation are about a quarter of the compile).
