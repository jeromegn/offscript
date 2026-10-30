# Large scripts

Lane: big-scripts. Goal: compile large real-world scripts (a browser's page
scripts) with little memory and small code, since a browser compiles them in
the background and keeps the compiled result (Wasm plus Wasmtime's native
code) in a cache that later visits map.

The benchmark is YouTube's player bundle `base.js`: 2,658,706 bytes, 9,461
lines, 5,113 `function` keywords, all inside one IIFE,
`var _yt_player={};(function(g){var window=this;...})(_yt_player)`.
Measurements are on a shared Ryzen 9 7950X (other agents running), CLI from
the `test262` profile (the JAWSM lowering crate is built at `opt-level=0`
there, so lowering times are pessimistic), compiled with
`compile --link runtime` and pinned with `taskset`. Peaks are `VmHWM`.

## Phase report

`FERROSCRIPT_TIMINGS=1` prints every compile phase to stderr: wall time,
RSS at its end and peak RSS during it (each phase resets `VmHWM` through
`/proc/self/clear_refs` after folding the peak so far into the phases still
open, so the process's own `ru_maxrss` is not meaningful in such a run),
plus the WAT, Wasm and serialized native code sizes. It covers reading and
bundling, parsing, lowering, every unit and whole-module pass, printing,
exception modernization, WAT parsing, Wasmtime compilation, runtime loading
and instantiation, and the run. Off, a phase costs one relaxed atomic load.

## Baseline (trunk `da60ece`)

| | Time | Peak RSS | Output |
| --- | ---: | ---: | ---: |
| Ferroscript `compile --link runtime` | 27.4 s | 2.0 GiB | 15,288,748 B Wasm |
| Wasmtime compile of that unit (1 CPU) | 69 s | 10.5 GiB | 93,189,944 B native |

Ferroscript phases: parse 1.3 s; lower 1.35 s (RSS 211 to 899 MiB: the
tarnik AST); hoisting 4.5 s and declaration pooling 7.0 s (both superlinear,
see below); other passes 4.4 s; names and tables 1.4 s; WAT printing 2.8 s
(171,577,530 bytes of text); exception modernization 1.0 s; WAT parsing
1.9 s. The 12.2 MB code section has 36,220 functions; one, the IIFE body,
was 1,202,102 bytes with 25,956 locals.

## Wasmtime's inlining memory

Wasmtime's inliner translates every function to Cranelift IR and keeps it
until the call graph is processed. Two things kept much more than the IR:

- A finished function returns its Cranelift context to the compiler's pool
  with the capacity of everything compiled in it (regalloc2's context,
  cleared IR buffers), and the next translation took it and kept it to the
  end; in the final fan-out the pool only grew.
- Functions that cannot take part in inlining still waited for the call
  graph.

The vendored Wasmtime (`src/compile.rs`, recorded in
`vendor/wasmtime/ferroscript.patch`) now releases the pool after each step
and finishes a function as soon as it can no longer matter: at translation
when it is over both the 250-value callee ceiling and the 2,000-value sum
threshold, which `should_inline` checks first; after its layer when it is
over the ceiling. Finished functions keep their call-graph edges, so the
strata and every inlining decision are unchanged; the runtime's native code
is byte-identical to the previous build's. (Dropping their edges instead
changed it: strongly connected components through a large function split.)

base.js unit, one CPU: 10.5 GiB to 1.85 GiB, 69 s to 45 s, 365 G to 361 G
instructions, the same 93,189,944-byte artifact. With inlining disabled the
peak is 1.30 GiB (0.96 GiB after splitting, below), so what is left of the
difference is the IR inlining has to keep.

## Splitting large functions

Two costs grew with the size of one function body: passes that rewrite an
instruction in place (`replace_current`, `replace_current_call_with_arguments`)
splice the containing list, which shifts the rest of the body, so a pass
over a flat body of n instructions with k rewrites cost O(n k) (45% of the
compile was `memmove`); and Cranelift compiles each function as a whole.

- The translator keeps each top-level statement of a function body of at
  least `jawsm::SPLIT_BODY_INSTRUCTIONS` (20,000) instructions in a block
  labelled `$fs_split`, for ordinary functions only (not generators, async
  functions, derived constructors or bodies with `using` declarations,
  which are transformed as a whole). Smaller bodies are unchanged.
- After every other pass, `src/function_splitting.rs` groups consecutive
  statement blocks into chunks of about 4,000 instructions and outlines each
  as a function. Locals the chunk shares with the rest of the function are
  parameters and, when the chunk writes them, results; locals only the chunk
  uses move into it. A `return` in a chunk stores the function's results,
  then returns status 1, the results and the written shared locals; the call
  site sets the locals and returns if the status is set. A chunk stays
  inline (its blocks unwrapped) if it branches to a label outside it, makes
  a tail call, contains raw instruction text, shares a non-defaultable local
  not yet set at the top level where it starts, returns from a function
  whose results have no default value, or shares more than 128 locals.
  `FERROSCRIPT_SPLIT_DEBUG=1` reports such chunks.

On base.js the IIFE became 84 chunks (none kept inline) and a 125 KB
prologue (hoisted declarations). Ferroscript: 27.4 s to 18.5 s (hoisting
4.5 s to 0.4 s, declaration pooling 7.0 s to 1.0 s), peak 1.45 GiB (WAT
printing), Wasm 15,199,350 bytes. Wasmtime: 45 s to 30 s, peak unchanged at
1.84 GiB, native code 92,173,936 bytes. No Zoo workload has a body that
large: their Wasm is byte-identical and instruction counts moved within
0.2%.

`tests/js/large-function-split.js` is a 1,400-statement function whose
statements cycle through what crosses chunk boundaries (hoisting, a local
shared by every chunk, closures, early returns, labels, try, loops,
`switch`, `this`, `arguments`, parameters and `let`/`const` TDZ); its output
matches trunk's in both configurations, linked and whole.

## Cached visits

A returning visit deserializes the native artifact, instantiates the
runtime and the unit, and runs the top level. For base.js, with the
artifact mapped (`Module::deserialize_file`): 4 ms to deserialize, 13 ms to
load the runtime's cached code and instantiate, 37 ms to run the top level
until the first missing browser API throws; 75 MiB peak RSS for the whole
process. Reading the artifact into memory first (`Module::deserialize`)
takes 80-90 ms and 222 MiB, since all 92 MB become resident. Hosts should
map the file.

Of the 93 MB artifact, `.text` is 58.2 MB; stack maps 12.5 MB, the address
map 6.2 MB, symbols 5.0 MB, `.eh_frame` 3.3 MB, exception tables 2.9 MB,
traps 1.5 MB, data 1.7 MB. Mapped, only the pages a visit touches are
resident (code that runs; stack maps during collections).
