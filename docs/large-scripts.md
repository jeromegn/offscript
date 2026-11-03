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

### Upstream note

The fix is independent of Ferroscript and could be proposed to Wasmtime
(`crates/wasmtime/src/compile.rs`, `CompileInputs::compile_with_inlining`).
Summary for an issue or pull request:

> With `Config::compiler_inlining(true)`, compiling a large module holds every
> function's `CompilerContext` until the call graph has been processed. Each
> finished function pushes its context back to `Compiler::contexts` with the
> capacity it grew to (notably `regalloc2::Ctx` and the cleared IR vectors);
> the next translation pops it and keeps it, and the final fan-out only
> pushes. On a 15 MB module (36k functions, mostly small) the peak was
> 10.5 GiB with inlining versus 1.3 GiB without.
>
> 1. Call `compiler.release_caches()` after each translation, each early
>    finish and each finish in the final fan-out: every output in this path
>    owns its context, so the pool holds only dead capacity.
> 2. A function whose IR size exceeds both the small-callee/callee limits and
>    `inlining_sum_size_threshold` can never be inlined and can never inline
>    (the sum check comes first), so finish it right after translation, and
>    a function that exceeds the callee limit right after its layer. Record
>    the early-finished functions' calls before finishing so they stay in
>    the call graph: removing their edges changes the strongly connected
>    components and therefore the strata and decisions.
>
>
> 3. A function over the callee limit can only take callees, when its layer
>    comes: drop its IR after translation (keeping its calls for the graph)
>    and translate it again then, with a validator rebuilt from the
>    `FuncToValidate` fields. This bounds the IR held to small callees.
>
> Output is byte-identical (checked on a 1.45 MB and a 15 MB module); the
> 15 MB module's peak dropped from 10.5 GiB to 1.85 GiB, its compile from 69 s
> to 45 s and instructions by 1%. Upstream's `should_inline` returns `true`
> after the sum check where Ferroscript's has a 250-value callee ceiling, so
> upstream would use the sum threshold alone for the early finish after a
> layer (no callee ceiling), and the full criterion at translation.

After that, the IR kept was that of every function that can still take
part: callees up to the ceiling and callers up to the sum threshold. A Wasm
function over the ceiling is needed only when its layer is processed, so
its IR is now dropped right after translation (its calls recorded, as for
early-finished functions) and translated again then, with a second
`FuncToValidate` built from the first's public fields. Translation is
deterministic, so the IR and every decision are the same: the runtime's
native code is byte-identical, and base.js's artifact has the same size.
base.js unit: 1.22 GiB to 0.80 GiB and 28.7 s to 25.6 s (fewer pages to
fault in outweighs the second translation); without inlining it is 0.66 GiB
and 20.9 s. This part is upstreamable too (item 3 below).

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

## Generators: copied continuations and state transfers

`AwaitKeywordTransformer` turns a generator (or async generator) into
continuation functions: every block, loop and suspension becomes a split
point. Two costs grew much faster than the source:

- **Copied continuations.** A split inside one arm of an `if` (or inside a
  `try`) moves the rest of the function into the continuation, while the
  other paths keep their own copy. Sequential such statements multiply:
  n statements `if (c) yield;` made 5, 7, 11, 19, 35, 67 functions for
  n = 1..6, and one 418-byte generator in base.js, four `try` statements each
  with a `yield*`, became 788 functions and 1,278,561 bytes of code (about
  5 MB of machine code). Before splitting, `add_join_points` now wraps an
  `if` or `try` that splitting takes apart (it contains a block, loop or
  suspension) in a block when more than 32 instructions follow it, so the
  code after it becomes one continuation, the block's end function, which
  every path calls. An `if`'s condition waits in a local, since a block
  takes no operands (operands beneath a splitting construct were already
  spilled).
- **Whole-state transfers.** Each continuation restored every field of the
  coroutine's state struct into locals on entry and built a new struct of
  every local at each exit, so its code grew with the coroutine's locals
  (one base.js generator had 266) rather than with what it does, and every
  transfer allocated. A coroutine activation runs one continuation at a
  time and each continuation leaves through exactly one save, after which no
  earlier state is read, so `compact_state_transfers` makes the state struct
  mutable and shares it: a continuation restores only the locals it uses,
  and each save stores only the locals it writes. The coroutine's first
  function, which has no state yet, still creates it.

Joins alone made small generators 7-27% larger (each join paid a whole-state
transfer); with compact transfers both changes shrink every case measured:

| Generator | Before | After |
| --- | ---: | ---: |
| `if (x & 2^i) yield i`, six times | 20,038 B, 67 functions | 4,978 B, 19 |
| `try { yield i } catch {}`, six times | 12,160 B | 9,816 B |
| `yield*` in `try`/`finally`, twice | 8,331 B | 5,881 B |
| base.js generator 4 (418 bytes of source) | 1,278,561 B, 788 functions | 22,860 B, 34 |
| base.js generator 12 (855 bytes) | 247,798 B | 23,942 B |
| base.js generator 2 (518 bytes) | 126,409 B | 29,492 B |
| base.js generator 6 (204 bytes) | 110,886 B | 9,774 B |

(Code section bytes of each standalone unit.) In base.js, generator code
went from about 2 MB to 0.2 MB.

## Per-function overheads

`src/late_cleanup.rs` runs after every other pass:

- The prologue computes `new.target` from the call metadata whether or not
  anything reads it, and Cranelift cannot drop it (the guarded `ref.cast`
  can trap as far as it knows): about 130 bytes of machine code per
  function. It is removed when nothing reads `$new_target`.
- Calls to the empty marker functions that passes look for
  (`$arguments_declared`, `$async_function_start`,
  `$fs_body_variable_scope`, `$fs_script_lexicals_instantiated`) are
  removed. Wasmtime inlines them away in a whole module, but a unit imports
  them, so each was a real call into the runtime on every function
  invocation. The runtime build checks that they are still empty.

In base.js: 13,934 computations and 15,877 marker calls.

Async functions (`src/ecmascript/async_lower.rs`) compile to one
continuation per basic block, and every continuation that can complete
inlined the settlement: settle the promise, then clear each reference field
of the frame, three instructions per field. It is now one function per async
function, called with `call` and `return` rather than a tail call, so an
exception from settling still reaches the continuation's handler as before.

## Host entries

Wasmtime gives every escaping function (exported, in a table or element
segment, or named by `ref.func`) an array-to-wasm trampoline, so that the
host can call it through a `Func`: in a unit that is every function, since
JS functions and scalar bodies live in the code tables. Ferroscript's
hosts call guest functions only through exports, and calls from Wasm
(`call_ref`, `call_indirect`) do not use the host entry. The vendored
Wasmtime's opt-in `Config::ferroscript_host_entries_for_exports_only`
(enabled in `host::runtime_config`) compiles the trampoline only for
exported functions; any other function reference's host entry is a stub
that aborts the process with a message (native code only). The option is
part of the engine's compatibility hash. base.js lost 36,220 trampolines,
7.1 MB of machine code, with their symbols and unwind information; Zoo
compile instructions fell 1.7-2.0%.

Every place the host enters guest code calls an export it looks up by
name: `wasi:cli/run@0.2.1#run` (`run`, the REPL, the conformance executor,
Test262 agents, the batch probe), `ferroscript.http.dispatch` and
`dispatch_ref` (HTTP sessions), `ferroscript.benchmark` and
`ferroscript.inspect`, and the runtime's helpers that dynamic code calls
(`runtime.get_func`). The function references the host handles are host
functions (`Func::wrap`: shared memory's allocator and host operations, the
dynamic compiler) or other instances' exports (the shared-memory accessor's
`op` and `copy`, an engine's entry points written into the runtime's engine
table, a dynamic unit's entry), which the guest calls with `call_ref` or
`call_indirect`, never through a host entry. No host code reads a guest
function reference out of a table, a global or an argument and calls it.
Timers, microtasks, FinalizationRegistry cleanup, Atomics.waitAsync and
realm switches run inside the guest. The browser target (outside this
repository) routes callbacks inside the guest and enters through exported
`init`, `event` and `frame` functions. So the abort is unreachable today; a
host that later calls a function reference it read from guest state must
use an exported function instead. `host_entry_tests` runs one program
through each of these paths, linked and whole.

## Smaller costs

- Scalar calls pass four argument slots, a count and the call metadata;
  most pass fewer arguments and no metadata, and each padding constant
  costs a move or a stack store per site. `fs_call_scalar0` to `3` take the
  function, the receiver and N arguments and tail-call `fs_call_scalar`
  (49,574 sites in base.js). Wasmtime inlines them in a whole module (its
  inliner turns a callee's `return_call` into a call); units import the
  runtime's.
- Creating a function was `new_function` and then `fs_function_with_site`,
  two calls into the runtime from a unit; `fs_new_function_at` does both
  (15,701 sites in base.js, 0.85 MB of machine code).
- The WAT printer re-indented every nested instruction's text for each
  enclosing level; it now writes through a line-prefixing adapter, with
  byte-identical output, and a program unit frees each function body once
  printed. Printing base.js went from 2.2-2.7 s to 1.2 s.

## Where base.js stands

| | Trunk `3a18c6b` | Now |
| --- | ---: | ---: |
| Wasm (unit) | 15,321,843 B | 11,319,748 B |
| WAT text | 171.6 MB | 122.8 MB |
| Ferroscript `compile --link runtime` | 27-44 s, 2.0 GiB | 13.5-20 s, 1.04-1.15 GiB |
| Wasmtime compile (1 CPU) | 69 s, 10.5 GiB | 25 s, 0.80 GiB |
| Native artifact | 93.2 MB (`.text` 58.2 MB) | 63.0 MB (`.text` about 37 MB) |
| Cached visit (mapped artifact) | 222 MiB, 55 ms | 167 MiB, 55 ms |

(Shared host; times vary by about 2x with load. The trunk compile time is
from two runs, 27 s at `da60ece` and 44 s at `3a18c6b` on a busier host.
The cached visit compares the first branch's head with this one, both on
CPU 19 with the artifact mapped: deserialize 4 ms, instantiate 12 ms, top
level 38.5 ms for both.)

Of the 64.2 MB artifact: `.text` 38.3 MB, stack maps 11.3 MB, the address
map 4.5 MB, symbols 2.5 MB, `.eh_frame` 1.6 MB, exception tables 1.7 MB.
Without the address map (`Config::generate_address_map(false)`, which only
removes Wasm offsets from trap backtraces) the artifact is 59.6 MB with the
same code; that is an embedder's choice, not changed here. Stack maps are
read only when a collection walks the stack.

Without inlining, Wasmtime compiles the unit in 20.9 s at 661 MiB (62.2 MB
of native code); with it, after re-translation, 25.6 s at 801 MiB.

## Data literals

A cached page visit still compiles the page's inline scripts, which change
on every visit; YouTube's are mostly data: `inline0.js` (761 KB,
`ytcfg.set({...})` with a 614 KB literal, and `setMessage({...})`) and
`inline1.js` (117 KB, `var ytInitialData = {...}`).

An object or array literal with at least `jawsm::DATA_LITERAL_VALUES`
(256) values that are all data compiles to a call of `$fs_data_literal` on
those values, encoded at compile time. Allowed: string literals, numeric
literals (also negated, so `-0` stays `-0`), `true`, `false`, `null`, and
such objects and arrays nested at most 64 deep. Keys must be identifier
names or string literals other than `__proto__`, which sets the prototype
in a literal; computed keys (numeric keys parse as computed), shorthands,
methods, accessors, spreads and holes keep the literal compiled.

The encoding (`jawsm::write_data_literal`) is 32-bit little-endian words:
each value starts with one whose low 3 bits are its kind (null, false,
true, a 29-bit integer, a double in the next two words, a string of that
many UTF-16 units padded to a word, an array of that many values, an object
of that many members) and whose upper bits are the integer, count or
length. An object's member is its key's data offset and UTF-16 length,
followed by its value. The key is normally an ordinary data string, which
the unit registers as a name. A tagged offset uses the text-key fallback
for names that must stay map-local (see [data-literals-recovery.md](data-literals-recovery.md)). A duplicate
key is resolved when encoding, keeping its first position and last value.
The encoding is raw data (`WatModule::add_raw_data`): not a name, so the
name tables and indexes of modules and units leave it out. Lazy batches
encode the literals of deferred bodies in their own data; their keys are
names the initial unit made canonical. A position-independent script unit
cannot hold its names' addresses, which its linker resolves per realm: a
key among the unit's names is its index in the unit's names, tagged with
bit 1, and `$fs_data_literal_keyed` reads it from the key table the linker
writes after the unit's data (one word per name; see
[position-independent-script-cache.md](position-independent-script-cache.md)).

Evaluating such a literal creates the same values as compiling it (ECMA-262
13.2.5.5 PropertyDefinitionEvaluation): new ordinary objects and arrays of
the running realm, data properties (writable, enumerable, configurable)
created in source order, so a duplicate key keeps its first position and
its last value; integer-like keys are then ordered by
OrdinaryOwnPropertyKeys. `$fs_data_literal` reads the encoding in one pass
and runs no user code: objects of more members than a shape holds get their
entries appended directly (the keys are distinct), smaller ones go through
`fs_define_literal_named` as compiled literals do, and strings stay
`StaticString` views of the encoding, as compiled literals' stay views of
their data. `tests/js/json-literals.js` and `tests/js/data-literals.js`
compare such literals with twins holding the same contents plus one
computed key (which stay compiled): keys and their order, attributes,
prototypes, `-0`, infinities, integers at the encoding's limits, lone
surrogates, control characters, duplicates, integer-like keys, fresh
objects, a replaced `JSON.parse`, and `__proto__` and holes staying
compiled; a unit test covers them in dynamic code.

The measurements in this section precede the map-local key fallback described
in [data-literals-recovery.md](data-literals-recovery.md); that fallback adds
four bytes per member to the encoding and a guarded branch to construction.

The JavaScript JSON.parse took 28 ms for inline0's 614 KB literal
(compiled construction: 1 ms), so these literals first compiled to the JSON
text of their values, parsed by a builder of their own and then by the
runtime's JSON parser reading the text in linear memory (docs/json.md). The
encoding replaced that: the parse scanned every unit of every string and
looked every key up by its text, and the text, a 1.25 MB data string, was a
name the unit registered, which the runtime's name index hashed again each
time it grew (16 M instructions while inline0's keys became run-time
names). On the three YouTube inline scripts (shim included, release,
`perf stat`): 323 to 269 M instructions; building their three literals
takes 1.1 M instructions in the runtime instead of 39 M (callgrind), and
inline0's encoding (1.22 MB) is slightly smaller than its text (1.25 MB).

A unit's data was printed into the WAT as three characters per byte and
lexed back, most of what was left of the compile; data of at least 4 KB
now goes into the parsed binary's data section directly.

`run` on one CPU, three runs each (the runtime's view takes about 37 ms of
each compile, once per process):

| | inline0 before | after | inline1 before | after |
| --- | ---: | ---: | ---: | ---: |
| Ferroscript compile | 119-181 ms | 77 ms | 55-65 ms | 38-40 ms |
| Wasmtime compile | 110-119 ms | 8.5 ms | 35 ms | 4.3 ms |
| Run | 3.0 ms | 6.4 ms | 2.0 ms | 2.6 ms |
| Wall | 0.25-0.34 s | 0.11-0.12 s | 0.11-0.12 s | 0.07 s |
| Peak RSS | 101 MiB | 101 MiB | 95 MiB | 91 MiB |

Evaluating inline0's top level took 4 ms (1 ms compiled, 28 ms through the
JavaScript JSON.parse). Small literals stay compiled: their code is short,
and a literal evaluated many times, in a loop or a hot function, would pay
the encoding's dispatch on each evaluation.

## Wasmtime configuration

Measured on the base.js unit (one CPU; the first three rows before
splitting and the patches above, the last two on the final unit):

| Setting | Compile | Peak | Native code |
| --- | ---: | ---: | ---: |
| Default (Cranelift `speed`, inlining) | 34 s | 10.7 GiB | 93.2 MB |
| `cranelift_opt_level(None)` | 31 s | 11.8 GiB | 108.1 MB |
| Single-pass register allocation | 28.5 s | 4.3 GiB | 144.6 MB |
| After the patches, default | 25.6 s | 0.80 GiB | 64.2 MB |
| After the patches, inlining off | 20.9 s | 0.66 GiB | 62.2 MB |

Lower optimization or a faster allocator saves little time and grows the
code, which a cache keeps resident; they are not worth it. On the same
unit, inlining costs about 5 s, 140 MiB and 3% more code (units' calls
into the runtime are imports that cannot be inlined, so it mostly
duplicates small unit functions into their callers); for whole programs
it is worth 10-15% on Zoo (docs/runtime-split.md). An embedder that cares
most about compile memory and cached code size could turn it off, though
the runtime shares the engine with units and would lose it too. Wasmtime
compiles a module's functions on every CPU the process may use (its
`parallel-compilation` feature; the Test262 executor stays serial): the
`base.js` unit on 8 loaded CPUs in 5.7 s instead of 23.1 s, peaking at
835 instead of 786 MiB, with the same native code (docs/compiler-throughput.md).
A background compiler that must bound its memory can set
`parallel_compilation(false)` or a smaller `RAYON_NUM_THREADS`.

Winch, Wasmtime's baseline compiler, is not an option for Ferroscript's
output in Wasmtime 50: `Config::compiler_panicking_wasm_features` gives it
the WebAssembly 2.0 feature set without GC types, plus extended constants,
memory64 and multi-memory, so GC, exception handling, typed function
references and tail calls (all WebAssembly 3.0, all used) are unsupported;
threads are supported. Using it as a first tier would need those four
proposals implemented in Winch upstream: struct, array, i31 and cast
instructions with the GC heap's barriers and stack maps, `try_table` and
`throw`, `call_ref` and `return_call`.

## What is left

For the browser's budget (a page's scripts compiled in the background in a
few seconds and a few hundred MiB, small cached code), base.js is the
outlier: Ferroscript about 15 s and 1.0 GiB, Wasmtime about 25 s and
0.8 GiB, 63 MB of native code (mapped on a cached visit, 167 MiB resident
for the process). The page's other scripts compile in 0.1-0.4 s each.
Candidates, with evidence:

- **Our compiler's memory** is the tarnik AST: 96 bytes per instruction
  plus a heap string for every name, about 600 MB for base.js at its
  peak. Interned names (a 4-byte id) and boxed rare payloads would bring a
  `WatInstruction` to about 24 bytes and remove most allocations; every
  pass matches on these types, so it is a coordinated change. Emitting
  binary Wasm instead of WAT text would remove the 123 MB text and the
  parse.
- **Machine code per operation**: most of `.text` is calls into the
  runtime, each with its arguments and the spills of live references for
  stack maps (11 MB of stack maps). The inline `new` sequence (4,613 sites,
  about 50 instructions each) could be one runtime call, but the class
  construction pass pattern-matches it. JS function wrappers (about 640
  bytes each) call their scalar body through the code table on purpose
  (see `call_arguments`); sharing one adapter per arity needs the call ABI
  to carry the code index.
- **Lazy compilation** (another lane): most of a page's functions never run
  on a visit; compiling a body on first call removes their compile time,
  memory and code.
- **Cold code**: the IIFE's top level (now 82 chunks) runs once; an
  interpreter or a compact bytecode for run-once code would cost less than
  its machine code.
- **Address map**: `generate_address_map(false)` saves 4.5 MB of the
  artifact (7%) with identical code, at the cost of Wasm offsets in trap
  backtraces; an embedder's choice.

## Cached visits

A returning visit deserializes the native artifact, instantiates the
runtime and the unit, and runs the top level. For base.js, with the
artifact mapped (`Module::deserialize_file`): 4 ms to deserialize, 12 ms to
load the runtime's cached code and instantiate, 38.5 ms to run the top
level until the first missing browser API throws; 167 MiB peak RSS for the
whole process now, 222 MiB at the first branch's head (same machine,
CPU and conditions). Reading the artifact into memory first
(`Module::deserialize`) adds 80-90 ms and makes all of it resident. Hosts
should map the file. (Earlier runs measured 67-75 MiB for the mapped case;
those conditions could not be reproduced, so only the paired figures are
given.)

Of the 93 MB artifact, `.text` is 58.2 MB; stack maps 12.5 MB, the address
map 6.2 MB, symbols 5.0 MB, `.eh_frame` 3.3 MB, exception tables 2.9 MB,
traps 1.5 MB, data 1.7 MB. Mapped, only the pages a visit touches are
resident (code that runs; stack maps during collections).
