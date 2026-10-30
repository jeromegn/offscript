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

## Wasmtime

For scripts with functions, Wasmtime's compile of the unit now takes
longer than Ferroscript's (release, loaded host: `spf.js` about 740 ms
against 340 ms, `webcomponents-sd.js` about 1 s against 0.3-0.6 s; the
inline scripts, mostly data, 7-17 ms). Measured on units (engine-wide
settings, so also applied to the runtime):

- **Inlining**: no effect on units (identical native code): their calls
  into the runtime are imports.
- **`cranelift_opt_level(None)`**: 15-20% faster compiles, 9-12% larger
  code. It is an engine setting, so the runtime and every program would
  lose optimization too; a per-module option needs a Wasmtime patch.
- **Parallel compilation** (the `parallel-compilation` feature, which this
  build leaves out): on 12 loaded CPUs, `spf.js` 490 to 260 ms,
  `webcomponents-sd.js` 970 to 555 ms, `scheduler.js` 88 to 64 ms, no gain
  for one-function units and up to 7 ms of thread-pool start-up. Compiling
  the feature in makes Wasmtime's `Config::new` default parallel, which
  the Test262 executor (`src/conformance.rs`, protected) would inherit, so
  it is left for the embedder: a browser compiling inline scripts at load
  would want it, a background compiler may not (memory).
- **Type section**: a unit carried all 114 runtime type definitions;
  defining only the ones it names cut `print(1)`'s unit from 11,731 to
  2,522 bytes and its Wasmtime compile from 5.8 to 4.4 ms.

## What is left

In expected order of benefit for load-time compiles:

1. Wasmtime: parallel compilation for load-time compiles (embedder
   choice, above), and a per-module Cranelift optimization level, which
   needs a patch to the vendored Wasmtime (`CodeBuilder` choosing a second
   compiler; module compatibility checks must accept both).
2. Cursor iteration clones every instruction (`InstructionsCursor::next`),
   about 10-15% of a medium unit: `String` names allocate on every clone.
   Interned names or a borrowing iteration API for the hot passes.
3. Per-unit work over the whole runtime that remains: `numeric_locals`
   builds a map of every function's arity (3,348 entries, sorted) and
   `function_tables::lower` sets of the runtime's 1,244 table entries, about
   3 M instructions each per unit; both could be built once per runtime.
   The fork still copies the name and data maps (`data_offsets`, about
   3 M).
4. The runtime view's remaining 14 ms (release): the manifest's remaining
   JSON, the baseline fingerprint (11 M instructions, recomputed to check
   regeneration) and the signatures `generate_module` still builds.
5. Lowering and parsing (JAWSM and boa), now the largest single phases for
   data-heavy inline scripts such as `inline0.js`.
