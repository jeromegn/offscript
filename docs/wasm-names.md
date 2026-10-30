# Names in the emitted Wasm

Ferroscript wrote its module as text and encoded it with `wat`, which turns
every `$identifier` into the `name` custom section. (Modules are now encoded
from their syntax trees through `wast`, with the same names after pruning:
docs/compiler-throughput.md.) Most of those names are
machine-generated and nothing reads them: the exception adapter
(`src/exceptions.rs`) labels every `block`, `if` and `try` `$fs_control_N` so
it can rewrite branch depths, Tarnik and JAWSM name locals `$temp-N`,
`$lhs-1` and so on, and every JavaScript function repeats the ABI parameters
`$scope`, `$this`, `$arguments`, `$meta` and `$parentScope`. In the minimal
program at `a1ac9d6` the name section was 652,014 of 1,434,146 bytes:

| Subsection | Bytes | Read by |
| --- | ---: | --- |
| local names | 420,302 | Wasmtime only with native debug info (not enabled) |
| label names | 143,163 | nothing |
| function names | 61,401 | Wasmtime backtraces, trap diagnostics, Test262 trap clusters |
| global names | 23,282 | disassemblers |
| field, type, tag, table, memory, other | 3,831 | disassemblers |

Of the local names, 189 KB end in a generated `-N` counter, 111 KB carry the
`fs_`/`__` prefixes of Ferroscript's passes, 56 KB are the repeated JS ABI
parameters, and about 54 KB are variable names written in the runtime DSL.

`src/wasm_names.rs` now drops the local and label subsections after encoding:
in `backend::finish_with_partition` (every whole-module, native, module-graph
and runtime artifact), after the RegExp engine and the normalizer are linked,
and for the script and direct-eval units that link against a separate runtime.
The module,
function, type, field, global, tag, table and memory names stay, so
backtraces, the source-map work and disassembly by function or global name are
unaffected. The text in `Artifact::wat` is unchanged. The rewrite replaces only
the name section's bytes in place (`Vec::splice`) and reads only section and
subsection framing, so it does not depend on the data or string layout; a
module without those subsections is returned unchanged.

`FERROSCRIPT_WASM_NAMES=all` keeps every name, for reading output with
`wasm-tools print` or a debugger; the output is then byte-identical to the
previous encoding. The separately compiled runtime that units link against is
cached under a different name in that mode, so a debugging session never reuses
a pruned runtime.

Nothing in the repository reads local or label names from a binary. The engine
linker (RegExp engine and normalizer) matches export names and copies custom
sections unchanged, and does not add the engines' names; the
runtime split identifies runtime functions by export names and builds its
manifest from the Tarnik module; realms work on the Tarnik module; Wasmtime
reads module and function names only
(`wasmtime-environ` `ModuleEnvironment::name_section`); and the profiling
scripts that print a module refer to functions and globals.

## Measurements

First measured on 2026-10-30 against the trunk CLI at `a1ac9d6` with
`scripts/perf-gate.py --cpus 12,13`, while other lanes loaded the host. At
`324fdf6` (eval, ES modules, the normalizer) the outputs are:

| Program | Before | After | Change |
| --- | ---: | ---: | ---: |
| minimal | 1,446,529 | 873,520 | -39.6% |
| raytrace | 1,930,299 | 1,298,041 | -32.8% |
| richards | 1,878,580 | 1,270,951 | -32.3% |
| navier-stokes | 1,892,568 | 1,278,579 | -32.4% |
| deltablue | 1,914,865 | 1,288,593 | -32.7% |
| splay | 1,504,657 | 904,803 | -39.9% |
| crypto | 2,050,921 | 1,365,652 | -33.4% |

With `FERROSCRIPT_WASM_NAMES=all` each is byte-identical to the `324fdf6` CLI's
output. The measurements below are from `a1ac9d6`:

| Program | Before | After | Change |
| --- | ---: | ---: | ---: |
| minimal | 1,434,146 | 870,673 | -39.3% |
| raytrace | 1,795,478 | 1,172,754 | -34.7% |
| richards | 1,743,749 | 1,145,656 | -34.3% |
| navier-stokes | 1,757,735 | 1,153,282 | -34.4% |
| deltablue | 1,780,034 | 1,163,298 | -34.6% |
| splay | 1,492,271 | 901,953 | -39.6% |
| crypto | 1,948,859 | 1,273,126 | -34.7% |
| `print(1)` unit (`--link runtime`) | 10,180 | 9,971 | -2.1% |
| richards unit (`--link runtime`) | 94,736 | 60,210 | -36.4% |

All other sections are byte-identical, and with `FERROSCRIPT_WASM_NAMES=all`
the whole module is. Ferroscript compile instructions changed by at most
±0.01% (the rewrite is one pass over the section headers and one splice), and
the Zoo workload instruction counts by at most 0.1%. Wasmtime's cost of loading
each module (a `run` of the minimal program, and of each Zoo driver with only
`Setup` and `TearDown`, which compiles the whole module) changed by at most
±0.01% in instructions (33.12 G for the minimal program, 37.5–48.3 G for the Zoo
drivers), as expected: Wasmtime skips these subsections. Peak resident memory
of the minimal run was about 1.04 GB either way, dominated by compilation.
Wall-clock figures are noise here. A gate run with one score repetition
reported raytrace, navier-stokes and deltablue 16–25% slower and splay 40%
faster for the same machine code; with the default five repetitions every
score was within 3.3%. The fastest of three compile CPU times then failed for
raytrace (0.81 s to 1.07 s) at an identical compile instruction count, while
richards moved 20% the other way.

The stratified Test262 sample (559 variants, shipping configuration) matched
every recorded trunk status (502 pass); its runs use separately compiled
runtimes and units, and trap diagnostics still name the trapping functions.
The merge-gate test binaries passed with
`FERROSCRIPT_JS_VARIANTS=default,unoptimized`.

Running the precompiled minimal program still takes 33 G instructions and
about 1 GB of peak memory, with or without names; a sampled profile of a Zoo
driver attributed most of the start-up to Cranelift compiling the
2,500-function runtime. That fixed cost, not the size of the module, dominates
small programs.
