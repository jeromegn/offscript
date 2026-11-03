# Compile throughput

Lane: compiler-throughput. Goal: fast compiles for ordinary scripts and the
scripts a browser compiles at page load (inline scripts, which change per
visit, and `eval`/`Function` code), which compile as units against the
separately compiled runtime (docs/runtime-split.md). The big-scripts lane
owns giant scripts, function splitting and output size (docs/large-scripts.md).

Measurements: Ryzen 9 7950X, shared with other agents (load 30-40 on 32
CPUs, so wall times vary by up to 2x between series), YouTube scripts from
`/data/ferro-agents/bench/youtube`, a Test262 case with the usual harness
(`assert.js`, `sta.js`, `propertyHelper.js`, `compareArray.js`; 25 KB) and
`built-ins/Array/prototype/map/15.4.4.19-8-c-ii-1.js`. Instructions are
`perf stat -e instructions:u` of the whole process, one CPU, warm runtime
cache; wall times are medians of five runs alternating between the two
CLIs. "Trunk" is `80848807`; "release" is `cargo build --release` of both
(the `test262` profile builds JAWSM at `opt-level=0`, so lowering and the
runtime view's regeneration are slower there).

## Where a unit's compile went

At the start (trunk `3662c9d`, `test262` profile, callgrind), compiling
`webcomponents-sd.js` (79 KB) as a unit took 4.65 G instructions:

| Part | Share |
| --- | ---: |
| Unit passes | 41% (of which 12% moving list tails after in-place splices) |
| Printing the unit as WAT | 19.5% (12% re-indenting nested text) |
| Parsing the WAT (`wat`) | 11% |
| Lowering | 6% |
| Rewriting legacy `try` in the text (`exceptions::modernize`) | 6.8% |
| Loading the runtime's view | 3% |

and a whole-module compile of `print(1)` (the merge gate's compile metric)
8.6 G: printing 2.5 G, parsing 1.2 G and the `try` rewrite 1.0 G. For
`print(1)` as a unit, 155 M of 225 M were the runtime's view, built once per
process: `jawsm::wasm::generate_module` building all 1,506 runtime bodies
(72 M) that were then dropped (17 M), the JSON manifest (23 M), its
hex-encoded names (15 M) and the baseline fingerprint (11 M). Every unit
then forked that view (22 M) and dropped the fork (4 M).

## Changes

1. **Runtime view** (`src/units.rs`). The `wasm!` macro builds a function's
   locals and body only when `tarnik_ast::keep_body` accepts its name
   (`with_body_filter`); the unit baseline keeps the 17 bodies unit passes
   read and the 13 the installers read or patch (`INSTALL_BODIES`), so the
   installers see what they see in a complete runtime.
   `units::tests::baseline_regenerates_the_bodies_it_needs` compares the
   filtered baseline with the full one, stripped, for both script
   configurations and the Test262 runtime. The manifest keeps its 3,348
   functions and 965 globals in one string and one sorted index each
   (`Entities`, binary-searched) and its names as one hex string (VERSION
   9). The translator's `string_offsets`, a copy of every data entry built
   for every translator, was never read and is gone; each `Runtime` keeps
   its baseline's global names.
2. **Forks share functions.** `WatModule` keeps functions behind `Rc` and
   copies one only when it is changed (`Rc::make_mut` in every `&mut`
   accessor), so forking a unit copies no runtime function.
   `function_tables::lower` changes only the three functions that hold
   code references instead of taking every function mutably.
3. **Passes rebuild lists instead of splicing.** `tarnik_ast::rewrite`
   moves a list's instructions into a new list; what precedes the current
   instruction is the rewritten output, so a call's arguments are its tail
   and replacing them costs their own length rather than the rest of the
   list. The binding rewrite, hoisting, and string and number pooling use
   it, with byte-identical output; a list without a site stays as it is
   (`rewrite_where`), since rebuilding a long list costs a fresh
   allocation of its length. In one function with a flat block of 20,000
   statements (one statement of the body, so function splitting does not
   bound it), trunk took 39.5 G instructions (binding rewrite 7.6 s,
   number pooling 1.8 s) and this 6.0 G (96 and 55 ms). Octane PdfJS
   (1.48 MB, the benchmark lane's `octane-pdfjs`) as a unit: 41.1 G at
   `56c5d36`, where number pooling took 6.3 s of an 8.7 s compile; 13.9 G
   on trunk `93595ce1`, whose function splitting already bounds most of
   its lists (pooling 184 ms); 10.2 G now (pooling 59 ms).
4. **Binary Wasm from the syntax trees** (`src/encode.rs`). Only a module's
   declarations (imports, memories, tags, types, tables, globals, element
   segments, exports) are printed and parsed, exactly as before; function
   bodies and data segments become `wast` syntax trees directly, legacy
   `try` blocks built as `exceptions::modernize` rewrote them, and `wast`
   resolves and encodes the module. Raw instruction text is parsed on its
   own. The bytes equal the text path's after the name pruning that
   already followed (the text path also named every block; those label
   names were pruned). A numeric branch label or a legacy exception
   instruction in raw text, an unknown tag or any other unexpected form is
   an error, and the module takes the text path. `FERROSCRIPT_ENCODE=text`
   forces the text path, `FERROSCRIPT_CHECK_ENCODE=1` takes both and
   requires equal bytes (units also require the same import names),
   `FERROSCRIPT_ENCODE_DEBUG=1` reports fallbacks. `Artifact::wat` is still
   filled for library callers (the REPL and the HTTP host read it, as do
   tests); the CLI's `compile`, `run` and `test262` commands turn it off
   (`set_wat_text`). A unit's runtime imports come from the names its
   functions contain, collected from their trees rather than their text;
   a unit function whose name the runtime also has is still printed, to
   compare hashes. Units of at least a million instructions free each body
   once converted, after checking that every function converts (so a
   failure still leaves the bodies for the text path).
5. **Units define only the runtime types they name**, with the types
   those name, each as the runtime's whole recursion group in the
   runtime's order, so they stay canonically the runtime's.

## Results

Instructions, release:

| Compile | Trunk | Now | Change |
| --- | ---: | ---: | ---: |
| `compile --link runtime print(1)` | 141.6 M | 68.5 M | -51.6% |
| `scheduler.js` (8 KB) | 391.4 M | 233.7 M | -40.3% |
| `network.js` (14 KB) | 568.5 M | 350.7 M | -38.3% |
| `spf.js` (38 KB) | 1,415.9 M | 907.6 M | -35.9% |
| `inline2.js` (43 KB, inline) | 153.5 M | 81.2 M | -47.1% |
| `webcomponents-sd.js` (79 KB) | 2,409.1 M | 1,508.6 M | -37.4% |
| `inline1.js` (117 KB, inline) | 170.8 M | 97.3 M | -43.0% |
| `inline0.js` (761 KB, inline) | 380.5 M | 304.5 M | -20.0% |
| Test262 case (`test262 compile`) | 359.0 M | 216.3 M | -39.8% |
| Whole module `compile print(1)` | 5,090.0 M | 2,916.5 M | -42.7% |
| One `eval` unit (1,000 distinct sources, per unit) | 51.4 M, 8.84 ms CPU | 33.6 M, 5.75 ms | -35% |

(The process counts include loading the runtime view once: release 34 ms
before, 14 ms now.)

Wall time, release, `compile --link runtime` from process start:

| Script | Trunk | Now |
| --- | ---: | ---: |
| `print(1)` | 47.0 ms | 23.1 ms |
| `scheduler.js` | 82.6 ms | 54.5 ms |
| `network.js` | 102.6 ms | 64.1 ms |
| `spf.js` | 252.3 ms | 190.4 ms |
| `inline2.js` | 44.9 ms | 22.7 ms |
| `webcomponents-sd.js` | 454.6 ms | 330.5 ms |
| `inline1.js` | 53.5 ms | 33.3 ms |
| `inline0.js` | 85.9 ms | 61.4 ms |

Phases, release, medians (ms):

| Phase | scheduler.js | | webcomponents | | Test262 case | |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| | trunk | now | trunk | now | trunk | now |
| Runtime view (once per process) | 34.1 | 14.1 | 33.8 | 15.4 | (cached) | |
| Parse | 2.5 | 2.6 | 22.7 | 25.5 | 4.6 | 5.2 |
| Fork the runtime view | 1.9 | 1.0 | 2.4 | 0.9 | 2.3 | 1.1 |
| Lower | 2.8 | 3.6 | 25.6 | 30.0 | 5.1 | 5.7 |
| Passes | 17.0 | 15.3 | 194.2 | 141.7 | 27.2 | 28.2 |
| Names, sources, tables | 3.3 | 3.3 | 45.1 | 40.9 | 6.2 | 5.8 |
| Print WAT / print declarations | 4.4 | 2.0 | 37.3 | 16.9 | 10.5 | 2.1 |
| Exception rewrite | 2.6 | — | 21.2 | — | 5.2 | — |
| WAT to Wasm / encode | 6.6 | 3.7 | 47.1 | 32.9 | 11.8 | 9.3 |

(Parse and lowering did not change; their spread is the host's.)

The merge gate (`scripts/perf-gate.py --reference` trunk): compile
instructions of the six Zoo workloads and the minimal program -38.7% to
-41.1%, compile CPU time -24% to -32%, output and workload instructions
unchanged (byte-identical modules). All 187 whole modules of a comparison
set (every `tests/js` script, the YouTube scripts but `base.js`, the six Zoo
workloads) are byte-identical to trunk's, and their units encode to the
text path's bytes under `FERROSCRIPT_CHECK_ENCODE=1` without falling back.

`compile --link runtime base.js` (2.7 MB): 17.1 s and 1,018 MiB peak on
trunk, 14.4 s and 924 MiB now (`test262` profile, loaded host; the encoder
peaked at 1,123 MiB before it freed bodies as it went).

## Load-time compiles (lane load-compile)

Release builds (`cargo build --release`, thin LTO, jemalloc), trunk
`54014ee8` against this branch, loaded host (load 20-35 on 32 CPUs),
runtime cached, CPUs pinned with `taskset`. Instructions are
`perf stat -e instructions:u`; wall and RSS are medians of 3-7 runs.

### Wasmtime: parallel compilation

Ferroscript now builds Wasmtime with its `parallel-compilation` feature, so
`runtime_config()` engines (the CLI, the library hosts, the HTTP host)
compile a module's functions on Rayon's pool: every CPU the process may use
(`RAYON_NUM_THREADS` or the CPU affinity bounds it). The Test262 executor
(`src/conformance.rs`) sets `parallel_compilation(false)`: the runner already
runs cases in parallel processes. Native code is byte-identical either way
(the runtime's 11.5 MB `.cwasm` has the same SHA-256).

| Compile | serial | parallel | peak RSS |
| --- | ---: | ---: | ---: |
| the runtime, cold (8 CPUs) | 4.78 s | 1.76 s | 235 to 277 MiB |
| `base.js` unit (8 CPUs) | 23.1 s | 5.7 s | 786 to 835 MiB |
| `webcomponents-sd.js` unit (4 CPUs) | 391 ms (wall 698) | 245 ms (wall 525) | 129 to 148 MiB |
| `zoo-raytrace` unit (4 CPUs) | 130 ms | 66 ms | 38 to 49 MiB |
| `micro-strings` unit, 15 KB (4 CPUs) | 18.2 ms | 12.9 ms | 29 to 31 MiB |
| `print(1)` unit (4 CPUs) | 3.7 ms | 4.3 ms | +1 MiB |

The cost is CPU time on idle pool threads and per-thread allocator
memory: `print(1)` takes 0.5% more instructions and 0.9 ms more CPU, 1,000
tiny `eval`s 1.67 s instead of 2.07 s of compile but 14% more CPU, and the
pool's arenas raise peak RSS by 5-20 MiB for mid-size units.

### Wasmtime: a quick tier for code compiled at load

The vendored Wasmtime gains a second Cranelift compiler per engine
(`Config::ferroscript_quick_compiler`, `CodeBuilder::ferroscript_quick`;
recorded in `vendor/wasmtime/ferroscript.patch` and its provenance file).
Optimization level and register allocator do not change a module's
interface, and Wasmtime's compatibility checks ignore both, so a quick
module links into the same stores, serializes with the engine's own
settings and deserializes in it; the engine's compatibility hash, and so
every cache key, is unchanged. Quick modules compile without inlining (it
does not apply to units, whose calls into the runtime are imports).

`units::quick_module` uses it for the units a script waits for: inline
scripts and `eval`/`Function` code (`dynamic.rs`). The cached runtime,
program units and linked external scripts keep full optimization.
`runtime_config` gives the quick compiler `OptLevel::None` with the
backtracking register allocator. Cranelift's single-pass allocator compiles
faster still, but Wasmtime documents it as not production-ready and outside
its security support, which rules it out for page scripts;
`FERROSCRIPT_QUICK_COMPILER=single_pass` (or `speed`) selects it for
measurement only, and `FERROSCRIPT_QUICK_UNITS=1` compiles program units at
the quick tier (uncached) so that benchmarks measure its code.

Wasmtime compile on one CPU and serialized native code, by setting (full is
the engine's, without inlining):

| unit | full | none (the quick tier) | single-pass | none + single-pass |
| --- | ---: | ---: | ---: | ---: |
| `octane-box2d` | 1,036 ms, 3,461 KiB | -14%, +11% | -24%, +51% | -40%, +62% |
| `zoo-raytrace` | 124 ms, 394 KiB | -12%, +7% | -33%, +52% | -39%, +62% |
| `app-vdom` | 112 ms, 371 KiB | -32%, +11% | -27%, +51% | -51%, +64% |
| `tooling-marked` | 394 ms, 1,343 KiB | -37%, +7% | -36%, +51% | -45%, +61% |
| `micro-calls` | 22.7 ms, 78 KiB | -15%, +5% | -19%, +36% | -39%, +41% |

Execution cost, measured by compiling 16 of the benchmark lane's workloads'
units at each tier (`scripts/bench.py run --engines ferro --quick`,
`FERROSCRIPT_QUICK_UNITS=1`; steady-state instructions per iteration against
full optimization): opt-level none +0.0 to +0.8% (`octane-box2d`,
`micro-calls`, `micro-props` +0.8%, `zoo-raytrace` +0.3%, the `app-*`
workloads 0.0-0.3%); with single-pass +0.0 to +3.2% instructions and, in an
interleaved cycles comparison, +13% cycles on `octane-box2d`, +6%
`zoo-richards`, +4% `zoo-raytrace`. Units spend most of their time in the
runtime, which stays optimized.

Octane CodeLoad (`eval` of jQuery 1.7.2 and the Closure Library, two
iterations): 1.77 s wall on trunk, 1.51 s on one CPU and 0.96 s on four now;
the jQuery eval's Wasmtime compile is 545 ms on one CPU at the quick tier
and about 140 ms on four.

### Our compiler at page load

On a cached visit of the YouTube watch page, Wasmtime's share of compiling
the inline scripts is small; our side and what it drives dominated
(`scripts/bench.py page`, one core):

| | trunk `54014ee8` | now |
| --- | ---: | ---: |
| full page, wall (min) | 259 ms (244) | 199 ms (193) |
| instructions / cycles | 3.35 G / 0.89 G | 2.91 G / 0.70 G |
| of which the three inline scripts (full page minus external scripts only) | 1.10 G / 0.43 G / 126 ms | 0.66 G / 0.25 G / 76 ms |
| scripts phase, same command and cache (anon MiB, peak MiB) | 166 ms (64.8, 125.8) | 134 ms (60.2, 120.5) |

- **Each large inline script was compiled twice.** A dynamic unit's data
  goes to an arena the host reserves before compiling (its offsets are in
  the code); the first reserve was 16 KiB, so any unit with more data was
  compiled again for a larger region (`inline0.js`'s data is 1.25 MB, its
  source 761 KB). The reserve is now 16 KiB plus three times the source's
  bytes (the YouTube inline scripts' data took 1.6-2 times); untouched
  pages cost no memory, and what a unit leaves is the next unit's.
- **Printing callees.** `translate_call` printed every callee to compare it
  with `eval`, `setTimeout` and `console.log`; an immediately invoked
  function printed its whole body (14% of the inline scripts' compile).
  `special_callee` gives the same answer from identifiers and simple
  property accesses.
- **Shared runtime lookups.** `numeric_locals` built a sorted map of the
  arity of every function in the unit's module (3,348 runtime functions) and
  `function_tables::lower` sets of the runtime's 1,244 code-table entries,
  for every unit. `Runtime` now computes both once
  (`RuntimeArities`, `RuntimeEntries`) and a unit adds only its own
  functions; the arity snapshot falls back to the full map unless the
  module still has every runtime function with the same counts. A tiny
  `eval` went from 30.4 M to 21.4 M instructions, `print(1)`'s unit compile
  from 125.1 M to 117.8 M; output is byte-identical (406 whole modules and
  units).
- **Reading the source.** Boa's `UTF8Input` read through `Read::bytes`, a
  `read` call per byte; it now reads 8 KiB blocks
  (`vendor/boa-parser/FERROSCRIPT.md`). `run_inline_script` encodes the
  script's UTF-16 straight into the store's memory.

Shim plus the three inline scripts, cached: 991 M to 634 M instructions
(-36%), 338 M to 216 M cycles.

### Inline scripts and dynamic compiles, second round (lane load-compile-2)

Release builds, trunk `91d72761` against this branch; instructions are
`perf stat -e instructions:u` (cycles and wall times on the loaded host
varied by up to 2x between series). `scripts/bench.py page`, one core:

| | trunk `91d72761` | now |
| --- | ---: | ---: |
| full cached visit, instructions | 2.89 G | 2.58 G |
| of which the three inline scripts (full page minus external scripts only) | 0.67 G | 0.42 G |
| external scripts only | 2.22 G | 2.16 G |
| peak RSS; anonymous MiB after the scripts | 131; 61 | 123; 55 |

Shim plus the inline scripts alone: 641 M to 494 M instructions. A unit
compile (`print(1)`, runtime cached) 123.5 M to 109.7 M; a script with six
`eval`/`Function` units 420 M to 371 M and 75 to 70 MiB peak.

- **The store's canonical names.** Each dynamic compile read every name
  earlier units had made canonical out of the store's memory (one
  allocation each), cloned the list into its request, and inserted every
  one into the fork's `data_offsets`; registering the unit's names read
  them all again. On the YouTube page that is 22,900 names per inline
  script. The store now keeps the list (`State::names`, checked against
  the table's address and count), requests share it, and the compiler
  thread keeps each store's names as a shared offsets layer that grows by
  the names linked since (`units::store_names`).
- **Shared offsets layers.** `WatModule::shared_data_offsets` holds maps of
  data placed by other modules, read after the module's own
  (`data_offset_of`): the runtime's names in a view, so forking it for a
  unit no longer copies them, and a store's names. `data_offsets` hash with
  foldhash instead of SipHash: a large literal's JSON text (1.25 MB for
  `inline0.js`) is a key, hashed for every lookup and layer, and
  `_add_data_raw` copied it twice.
- **Source copies and hashes.** The store's reuse key for dynamic units is
  hashed once and compared in full instead of copying the source twice
  and hashing it twice; the request takes the source instead of a copy;
  eval and inline sources are not copied again before parsing; ASCII
  sources are decoded from memory, written into it and hashed for
  `Function.prototype.toString` without UTF-16 iterators.
- **Script identities on cached visits.** Mapping a cached unit registered
  its scripts' text by computing their identity (FNV-1a over UTF-16, about
  2.5 ms for `base.js`); it is now computed when `script_source` asks for a
  script of that length.
- **Boa.** String literals take runs of plain ASCII characters from the
  input buffer in one step (`vendor/boa-parser/FERROSCRIPT.md`).
- **Compiler threads.** `compile_script` and the other library entries ran
  each compile on a new thread, which rebuilt the runtime view (about 35 M
  instructions) and dropped it; `eval`/`Function` had a thread of its own
  with a second view. Compiles now run on a pool that keeps up to two idle
  threads with their views (`units::on_compiler_thread`), shared by both;
  the view's fingerprint is hashed without building its text (same value).

Octane CodeLoad is unchanged (7.28 G to 7.27 G instructions per iteration):
it is Cranelift's compile of the jQuery unit and our passes over it
(`numeric_locals`, instruction clones), not names or sources.

### Inline scripts and the runtime view, third round (lane load-compile-3)

Release builds, trunk `9fa320e6` against this branch, instructions from
`perf stat -e instructions:u` (wall times on the loaded host are noisy).
Trunk by then executed the YouTube page's external scripts in 0.38 G
instructions, so its three inline scripts were over half of a cached visit.

| | trunk `9fa320e6` | now |
| --- | ---: | ---: |
| full cached visit (`bench.py page`), instructions | 0.87 G | 0.66 G |
| of which the three inline scripts | 0.49 G | 0.28 G |
| wall (min), loaded host | 228 ms (169) | 107 ms (102) |
| peak RSS; anonymous MiB after the scripts | 130; 51 | 120; 45 |
| shim and the three inline scripts alone | 528 M | 312 M |
| `print(1)`'s unit compile, runtime cached | 108.8 M | 94.9 M |

- **The inline script's text.** `fs_page_inline_run` copied the text the
  host wrote into memory into an `I32Array` a unit at a time, built a
  string from it, and the dynamic compiler's staging wrote it back to
  memory a unit at a time. The text is now passed as a static string over
  the host's copy, which the staging copies with one `memory.copy`: shim
  and inline scripts 459 M to 321 M instructions.
- **The runtime view's manifest** is stored with postcard instead of JSON
  (`{name}.manifest`; 3-4 ms of every process's first unit before), checked
  against its Wasm with a foldhash `wasm_check` instead of hashing the
  1.4 MB Wasm with FNV, and shared between compiler threads' views
  (`Arc<Manifest>`). The view's load: 44 M to 31 M instructions.
- **`call_protocol::mark`** decoded every data segment of the unit to a
  string (every runtime name and a large literal's 1.25 MB JSON text) to
  find the few names of scalar entries: 31 M instructions on the inline
  scripts. It now compares segments' bytes with those names' UTF-16 bytes,
  only for segments no longer than the longest.
- **Boa**: `\u`/`\x` escapes without a string per escape, the ASCII run
  scan eight bytes at a time, and a shortcut for literals that end an
  `AssignmentExpression` (`vendor/boa-parser/FERROSCRIPT.md`).
- **JSON-literal text**: runs of units that need no escape are copied at
  once; ASCII sources are narrowed from memory and their line starts found
  eight bytes at a time.

Whole modules and units are byte-identical to trunk (458).

### String literals and interning (lane load-compile-4)

Measured on top of the encoded data literals (docs/large-scripts.md), whose
compile and evaluation took most of the inline scripts' remaining cost:
release builds, `perf stat -e instructions:u`, CPU 13, median of five,
alternating the two CLIs.

- Boa read an escape sequence one character at a time, about 450
  instructions for each of `inline0.js`'s 26,824 `\uHHHH` escapes;
  `UTF8Input` now takes the common ones from its buffer in one step
  (`vendor/boa-parser/FERROSCRIPT.md`).
- The interner keeps every new string in UTF-8 as well; for ASCII it now
  narrows the units instead of decoding them (`vendor/boa-interner`, a
  vendored copy of `boa_interner` 0.20.0 with that one change).

| | before | after |
| --- | ---: | ---: |
| `compile --link runtime inline0.js` | 173.7 M | 156.9 M (-9.7%) |
| `compile --link runtime inline1.js` | 59.9 M | 57.8 M (-3.5%) |
| `compile --link runtime inline2.js` | 54.0 M | 53.0 M (-1.9%) |
| run shim and the three inline scripts | 264.0 M | 244.0 M (-7.6%) |
| run shim only | 36.2 M | 36.2 M |
| cached visit (`bench.py page`), inline scripts | 237.4 M | 217.5 M (-8.4%) |

Outputs are byte-identical (the Zoo gate's Wasm sizes); its compile
instructions move by -0.0 to -0.1%. A script without escapes pays the
check for one at each literal's end: the 561 KB `lit-table` test script
compiled inline took 0.3% more instructions.

## What is left

In expected order of benefit for load-time compiles:

1. Inline scripts: large literals now evaluate from a compile-time
   encoding (docs/large-scripts.md) and their escapes lex in one step (above);
   what remains is the rest of their compile (names, passes, Wasmtime) and
   building the literals' objects.
2. The runtime view on first use per process (about 31 M instructions):
   regenerating the declarations (`generate_module`, about 9.5 M and 20 MiB
   resident with code pages), installing the prelude (5.7 M), the manifest
   (6.2 M) and its fingerprint (5.1 M, recomputed to check regeneration).
3. Large dynamic units (Octane CodeLoad's jQuery): Cranelift, and our
   passes' instruction clones; `call_protocol`'s graph is built over the
   whole module for each unit.
4. Cursor iteration clones every instruction (`InstructionsCursor::next`):
   `String` names allocate on every clone. Interned names or a borrowing
   iteration API for the hot passes.
