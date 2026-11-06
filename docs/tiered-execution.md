# Tiered execution: an interpreter tier, and the runtime's fast paths

Status: tier 0 remains opt-in. The fourth load-cost checkpoint integrates
`abb72232`. Under the user's **shared runtime including fixed engines** cache
definition, post-gate medians pass two seconds: **14.860 G instructions / 1.820 s**
for Full CLI and **13.574 G / 1.620 s** for the Bowser quick-configuration probe.
All 15,451 base.js source functions start interpreted; one tiers up. Combined
native bodies through load occupy **1,289,445 bytes**. Guarded class recipes save
69,288 native bytes; Boa still parses/analyzes eagerly (3.457 G instructions).
The full phase-1 matrix now preserves identical **91,595/91,698** passing
Test262 variants at shipping off/0/infinity/2, including a fresh threshold-2
repeat. Both compiler configurations pass 688 linked JS cases at infinity/2;
all seven default-off Wasm artifacts remain byte-identical and the six Zoo
instruction comparisons pass (worst **+4.4083%**). The unoptimized comparison
retains 17 failures also reproduced with tiering off unoptimized. Lazy Boa
parsing remains open; the final dated section records the matrix and gates.

The phase-0 dispatch stop criteria were exceeded; their results
remain below. The note asks what
would make compiling JavaScript 5-10x faster, and what would bring run time
to V8 jitless (2.6x fewer instructions today). Its answer is that both
problems come from one property of the design: every function is compiled
the same way, ahead of its first run. The system can neither skip code that
never runs nor afford to specialize code that runs hot. The first part
proposes a bytecode interpreter inside the precompiled runtime as tier 0,
with today's compiler as tier 1 for hot functions. The second part lists the
runtime changes that V8 jitless's speed depends on and that Ferroscript
lacks. V8 jitless is an interpreter, yet it runs the benchmark suite in 2.6x
fewer instructions than Ferroscript's compiled code.

Measurements: trunk `7ef9b3a1`, release build
(`/data/ferro-agents/trunk/target/release/ferroscript`), Ryzen 9 7950X
shared with other agents (load 7-23), one pinned CPU,
`FERROSCRIPT_COMPILER_THREADS=1`. Node v24.21.0 `--jitless` is the V8
reference (the scoreboard used v26). Instructions are `perf stat -e
instructions:u` and are the primary metric. Times are single runs on a
loaded host and only indicative.

## Where compile time goes

From source to code that can run, one CPU:

| Script | Ferroscript | V8 bytecode (`--jitless`, `new vm.Script`) |
| --- | --- | --- |
| `dom-shim.js` + `base.js` (2.67 MB; V8: `base.js` alone) | our compile 7.25 s (53.9 G instructions, 560 MiB peak) to 11.85 MB of Wasm, then Wasmtime ~10.9 s (quick tier, no fuel) to 56.8 MB of native code: **~18 s, 158 G instructions** | **161 ms** with every function compiled (`--no-lazy`), 8.2 MB of code cache; 50 ms lazily |
| `spf.js` (38 KB) | our compile 0.07 s (0.8 G) to 198 KB of Wasm, Wasmtime ~0.2 s (1.9-2.4 G) to 0.89-0.97 MB of native code | **3.4 ms** (`--no-lazy`), 119 KB |

Each byte of JavaScript becomes 4.4-5.2 bytes of Wasm and 21-25 bytes of
native code. V8's code cache is about 3 bytes per source byte.

Our compile of `base.js` by phase: parse 0.59 s, lower 0.51 s, passes
3.16 s (numeric locals 1.29, lexical locals and bindings 0.85, generators
0.30, scalar call arguments 0.21), names, sources and tables 0.91 s, encode
0.94 s, the rest under 0.2 s each. No phase dominates. That is why work on
single passes (borrowing cursors, interned names, hashing) gains 10-15% per
step.

What the existing notes already establish:

- **Most of the compiled code never runs.** 173 of 14,513 function bodies of
  `base.js` run during the page load (1.2%). Functions that never run make
  up at least 74% of the Wasm bytes and 75.7% of Wasmtime's compile time
  (docs/compile-time.md, "Cold code").
- **The Wasm is expensive to compile per operator.** It costs 2.1x
  SpiderMonkey's Wasm per operator and yields 2.6x the native code. 13.9% of
  the operators are calls, 96% of them to runtime imports. Each one spills
  and reloads the GC references live across it, and saves and reloads fuel.
- **Improving the current pipeline has a ceiling.** Measured or estimated
  per item:
  - No fuel: -20% of Wasmtime's instructions.
  - One adapter per arity instead of 14,068 per-function adapters: -14%.
  - The single-pass register allocator: -29%, but Wasmtime does not support
    it for untrusted code.
  - Lazy compilation: first visit to `base.js` 21.7 s → 12.3 s.
  - Our own compile: per-function parallelism gives at most 2.9x on 8 cores
    (Amdahl, docs/compile-time.md), and only on its ~40% share.

  Together these come to roughly 2-3x, not 5-10x, because Cranelift still
  compiles every function that might run.

## Where run time goes

`bench/objects/op-costs.py` runs one operation in a loop, in Ferroscript
(cached unit) and in V8 jitless. Results are instructions per operation,
with the empty loop subtracted:

| Operation | Ferroscript | V8 jitless | ratio |
| --- | ---: | ---: | ---: |
| empty loop iteration (not subtracted) | 32 | 130 | 0.25 |
| direct call `f(t)` | 61 | 194 | 0.31 |
| call of a closure-captured function | 136 | 211 | 0.65 |
| method call `o.m(t)` | 222 | 242 | 0.92 |
| `o.x + 1` on a boxed double | 149 | 166 | 0.90 |
| array element read | 143 | 127 | 1.13 |
| literal `{x: t}` (with GC) | 1,441 | 1,286 | 1.12 |
| own read `o.x`, local `o` | 83 | 53 | 1.58 |
| own read, closure-captured `const o` | 99 | 82 | 1.20 |
| own read, top-level `var o` | 114 | 72 | 1.58 |
| own read, top-level `const o` | 255 | 82 | **3.09** |
| four-shape read `objs[i & 3].x` | 318 | 204 | 1.56 |
| write `o.x = t` | 187 | 83 | 2.27 |
| inherited read (class method) | 220 | 82 | 2.67 |
| string `===` | 196 | 98 | 2.01 |
| `('a' + i).length` | 1,635 | 582 | 2.81 |
| `Map.get` with a built string key | 2,571 | 802 | 3.21 |

The compiled code (loops, locals, direct calls) costs a quarter to a third
of what V8's interpreter spends on it. Every operation that enters the
runtime costs 1.2-3.2x V8's handler. The scoreboard agrees
(bench/RESULTS.md, `868ae6ff`): compiled JavaScript is 4.7% of real code's
cycles. Shares of real-code cycles, each with Ferroscript's instruction
ratio to the best reference:

| Family | Share of cycles | Instruction ratio |
| --- | ---: | ---: |
| property access | 33.5% | 1.88x |
| call dispatch | 21.7% | 1.68x |
| GC | 11.8% | 2.17x (copying collector, before the generational default) |
| numbers | 11.6% | 1.73x |
| RegExp | 8.1% | 5.25x |

Two consequences follow:

1. **Compiling buys little for cold code.** For code that runs once or a few
   times, nearly all its cost is in runtime helpers whatever calls them. An
   interpreter calling the same helpers would pay its dispatch overhead on
   top of them, a cost V8 jitless shows to be affordable. Compiling that code
   costs about 20 native bytes per source byte and several milliseconds per
   kilobyte.
2. **Run-time parity is a runtime problem.** Better code generation cannot
   close it, because the generated code is already the cheap part.

## Part 1: tier 0, a bytecode interpreter in the runtime

### Shape

- **Bytecode compiler (Rust, in the compiler).** It parses, runs scope
  analysis, and emits register bytecode in one pass over each function, with
  no Wasm and no Cranelift.
- **Interpreter (Wasm, in the runtime module).** The runtime is compiled
  once at full optimization and cached, as today. Its handlers call the same
  runtime functions that compiled units import: `fs_read_named_property_at`,
  `set_property_value_at`, the `fs_call_scalar*` frontends, the arithmetic
  helpers, `fs_new_function_at` and so on. The handlers sit in the same
  module as those helpers, so Wasmtime's module-wide inliner can inline the
  small ones into them. Unit code cannot do that today, because it reaches
  every helper through an import.
- **Tier 1 is today's compiler.** It runs per function and is triggered by a
  counter instead of by being next in the script. Its native code is cached
  as lazy batches and units are today.

Tier 0 runs only user code. Built-ins stay compiled runtime functions and
are called the same way from both tiers.

### Why this fits the existing design

Most of the mechanism that tier 0 needs already exists for lazy compilation
(src/lazy.rs, docs/lazy-compilation.md):

- **A function body can change after its closure exists.** `Function.func`
  is mutable, and a lazy stub (`fs_lazy_enter`) points the closure being
  called at its compiled body and marks it plain. An interpreted function is
  a closure whose `func` is the interpreter's entry. Tier-up heals the
  closure as a lazy stub does.
- **Inner functions resolve free names through Scope storage.** The binding
  optimizer keeps a deferred function's free names in `Scope` slots and
  records where each resolves, so the batch compiles against the layout the
  rest of the program uses. Tier 1 compiling one hot function against Scope
  layouts that tier 0 defined is the same problem. `units::Runtime::
  compile_lazy` is most of tier 1's entry point.
- **Functions can carry a descriptor.** A source-defined function's
  `Function.source` can hold the address of its descriptor in linear memory
  (`fs_function_with_site`, bit 4 of `strict`). Every interpreted function
  would have one. The descriptor gains the bytecode's offset,
  register count, handler table, the tier-up counter and the tier-1 entry
  once compiled.
- **Inline caches live in linear memory.** Read sites get 24-byte cells
  (`lookups::read_sites`), and the `_at` helpers take a cell address. A
  bytecode operand can carry the same cell address. Tier 0 then warms the
  caches, and tier 1 can reuse the site's cell and read its feedback.
- **Fallback by function.** Lazy selection already classifies functions it
  cannot defer: direct `eval`, `with`, `super`, private names of an
  enclosing class, `new.target` in arrows. Tier 0 can begin with a subset
  of the language and compile everything else eagerly through tier 1,
  growing its coverage without a flag day.

### Bytecode

- **Format.** An accumulator plus registers (Ignition's shape: operands are
  few, so bytecode is small and emission is fast). One-byte opcodes with
  variable-width operands (a wide prefix). Stored in linear memory, so
  dispatch reads are plain loads under guard pages, not GC array accesses.
- **Operands.** Registers; constant-pool indices (a GC array per script for
  strings, boxed numbers and templates); runtime name keys (the module-data
  offsets the helpers already take); site cell addresses; jump offsets.
- **Per function.** A parameter count, a register count, Scope layout and
  depth, a handler table (pc range → handler pc, for `try`/`catch`/
  `finally`), and a source position table for `Error.stack` and
  `FERROSCRIPT_PERF_MAP`.
- **Bindings.** A binding that is not captured, not reachable by direct
  `eval` or `with`, and not in TDZ-checked shared storage is a register.
  Captured bindings are Scope slots, with the same rule and layout
  bookkeeping that compiled code uses (`bindings.rs`, environments).

### Interpreter

- **State:** `pc` (i32), `acc` (anyref), and a frame. Registers live in one
  store-wide register stack (`[mut anyref]`, grown by doubling) with a frame
  pointer, so a call allocates nothing. Frames that must outlive the call
  (generators, async functions, mapped `arguments`) copy their register
  window into a heap array when they suspend, and back when they resume.
- **Dispatch:** the spike compares two forms (below):
  - one function with `loop` and `br_table`, its handlers inline;
  - tail-call threading, where each handler is a function ending in
    `return_call_indirect` through an opcode table. Wasmtime supports tail
    calls, and the runtime already uses them.

  V8's handlers end in an indirect jump, which Wasm does not have.
- **Calls:** a call site passes its arguments in registers to the existing
  scalar frontends, so an interpreted caller of a compiled callee looks like
  compiled code. An interpreted callee's generic and scalar entries are the
  interpreter's (`fs_interp_entry`), which finds the bytecode through
  `Function.source`. JavaScript calls between tiers therefore need no
  protocol of their own.
- **Exceptions:** each interpreted frame runs its dispatch loop inside a
  `try_table` that catches `$JSException`. It looks up the handler table by
  `pc`, and either continues at the handler with the exception in `acc` or
  rethrows. `GeneratorReturn` and the iterator-closing rules follow the
  existing lowering's semantics.
- **Generators and async functions:** a suspension saves `pc` and the
  register window in the generator object and returns. They need no
  state-machine transform (the "generators, async, await" pass is 0.30 s
  of `base.js` today).
- **Budgets:** the interpreter counts back-edges and calls itself, so
  interpreted code can be budgeted without Wasmtime fuel. Fuel is an
  engine-wide setting, so this bears on part 2's fuel question.

### Tier-up

- **Counters.** A function's counter grows on entry and on loop back-edges,
  weighted. At a threshold it asks the host to compile the function:
  - The CLI compiles it at once, in a batch like `compile_lazy`.
  - Bowser compiles in the background; the interpreter keeps running.
- **Installation.** The descriptor receives the tier-1 entry. The next call
  through `fs_interp_entry` finds it, tail-calls it and heals the closure
  being called. Closures created afterwards get the compiled code directly.
- **Controls:** `FERROSCRIPT_TIER_THRESHOLD`:
  - `0`: compile before the first run, which is today's behaviour;
  - `inf`: tier 0 only;
  - a small number such as `2`: stresses tier changes in the middle of a
    test.

  An environment variable lets Test262 run every mode without changing the
  runner, adapter or gates (AGENTS.md).
- **No on-stack replacement in the first version.** A function in a long
  loop finishes in tier 0. The native cache's profile (`EagerProfile`:
  functions a profile says ran at load stay eager) can be extended so that a
  later visit compiles, or maps from the cache, the functions that were hot.
  Whether real pages need on-stack replacement is a measurement for phase 3.
- **Feedback for tier 1.** Tier 1 gains inline fast paths on monomorphic
  sites (part 2, R4). It reads the site cells tier 0 warmed. A failed guard
  calls the generic helper, so no deoptimization is ever needed.

### What it changes

These are estimates to be checked by the spike and the phases:

| | Today (measured) | With tier 0 (estimate) |
| --- | --- | --- |
| `base.js`, source to first statement | ~18 s, 158 G instructions | parse 0.59 s (boa) plus bytecode emission (V8's whole eager compile is 0.16 s): **under 1 s, ~20x** |
| `spf.js` | 0.25-0.36 s | parse 8 ms plus emission: ~10-20 ms |
| Native code compiled at load | all of it (57 MB for `base.js`) | none; tier 1 compiles hot functions in the background |
| Compile peak memory (`base.js`) | 560 MiB | about the parse's (239 MiB resident after boa's parse today) plus bytecode; less if the AST is dropped per function |
| Tier 1's total work | every function | functions that get hot: under the 25% of today's work that runs at all |
| Hot code, steady state | today's | tier 1 code against fixed Scope layouts: lazy mode measured +2.2% instructions (Zoo +5.5%, `micro-global-vars` +47%, not yet explained) |
| `eval`, `new Function`, inline scripts | compiled at run time (`tooling-uglify` spends run time in `regalloc2`) | interpreted at once; compiled only if hot |

Other effects:

- For Bowser, a realm no longer needs every external script cached to run on
  Ferroscript (docs/lazy-compilation.md, "Deployment model"). An uncached
  script starts in tier 0 in the same realm. Whether first visits keep
  running on QuickJS becomes Bowser's choice rather than a requirement.
- Tier 0's speed is unknown until the spike. Bowser runs first visits on
  QuickJS today, so QuickJS-NG's per-operation cost is an acceptable floor;
  the target is within 1.5x of V8 jitless on the table above.

### Risks

- **A second engine.** Tier 0 and tier 1 must agree on every semantic
  detail. Because both call the same runtime helpers, divergence is limited
  to control flow, bindings and the call frame. Mitigations:
  - run Test262 and `tests/js` with the threshold at `0`, `inf` and `2`;
  - compare the benchmark digests in all three modes;
  - add a differential fuzzer that runs each Test262 case with tiering
    forced at random calls.
- **Dispatch cost in Wasm.** There is no computed goto, `br_table` costs a
  bounds check and a table load, and Cranelift's code for a large loop with
  hundreds of targets is unknown. The spike measures it first.
- **Number boxes.** Registers are `anyref`, so every number above 255 in a
  register is a heap box. Code that stays in tier 0 allocates more than its
  compiled form, which proves Numbers and keeps them in `f64` locals. Small
  integers in `i31` (part 2, R3) would remove most of these boxes.
- **Run-once loops.** A long loop in a function that runs once stays in
  tier 0 until on-stack replacement exists.
- **`try_table` per interpreted frame.** Values live into the handler stay in
  stack slots, and the frame entry may cost a little. Measured in the spike.
- **Gates.** `scripts/perf-gate.py` measures whole-module compiles and Zoo
  scores. Tier 0 stays opt-in (`run --tiered`) until the user decides how the
  gate should count a tiered compile. Its Zoo score is unaffected, since
  forced tier 1 is today's code.

## Part 2: the runtime's fast paths

Since compiled JavaScript is under 5% of the cycles, closing the 2.6x gap to
V8 jitless means changing the runtime functions and the rules they rely on.
In expected order of benefit per unit of work:

- **R1. Fuel (Bowser's decision).**
  - Fuel adds 34-64% to run-time instructions at full optimization, and
    41-120% over full optimization at Bowser's quick tier with fuel. It is
    20% of Wasmtime's compile and 18% of the native code
    (docs/compile-time.md). Epoch interruption alone is about 3% of the
    code.
  - The scoreboard ran without fuel, so Bowser's own gap to V8 jitless is
    wider than 2.6x.
  - Tier 0 counts its own work, so Bowser could turn Wasmtime fuel off (an
    engine-wide setting): budgets from the interpreter's counts, and epochs
    for compiled code.
- **R2. Shapes that keep objects fast.** These objects become dictionaries
  today (docs/object-model.md, "Cliffs"):
  - every `F.prototype` (its `constructor` is non-enumerable);
  - accessors;
  - `freeze` and `seal`;
  - `delete`;
  - more than 64 keys;
  - a full shape table.

  Own reads also validate a cached slot by comparing the key (six dependent
  loads), with no check of the shape's identity. V8 keeps attributes and
  accessors in the hidden class and keeps prototypes in fast mode. Proposed:
  - shapes that carry attributes and accessor slots;
  - prototypes that stay compact;
  - inline caches that compare shape identity;
  - prototype validity cells, so an inherited read checks the receiver's
    shape and a cell instead of walking the chain;
  - four-entry polymorphic caches, with a megamorphic cache behind them.

  Evidence:
  - inherited read 2.67x and write 2.27x V8 jitless;
  - property access 33.5% of real code at 1.88x;
  - `app-objects` 7.27x and `tooling-source-map` 3.70x, both
    `propertymap_get`.
- **R3. Small integers as `i31`.** Every Number outside 0-255 is a 32-byte
  heap box. V8's Smis never allocate.
  - Numbers (11.6%) and GC (11.8%) together are a quarter of real code's
    cycles.
  - docs/boxed-numbers.md (option C) rates this the costliest change: `i31`
    already encodes booleans, `null` and private markers, so Numbers need a
    tag, behind one `is_number` abstraction introduced first.
  - It also makes tier 0's registers mostly allocation-free.
- **R4. Inline fast paths in tier-1 code.** A monomorphic own read costs 83
  instructions as a call (V8: 53). Inlined, it would be a shape compare and a
  load. Inlining every site would grow code and compile time, which is
  affordable only when tier 1 compiles hot functions alone. This is where
  tiering pays on the run-time side.
- **R5. Top-level `const` and `let` reads.** A read costs about 140
  instructions more than the same read of a top-level `var`, and about 155
  more than a closure-captured `const`. This is a small, contained fix.
  Bundled code reads its top level through closures, so the effect on real
  code needs measuring before it is ranked higher.
- **R6. Strings, `Map` with string keys, RegExp.**
  - Concatenation is 2.81x V8 and `Map.get` 3.21x.
  - RegExp is 5.25x on 8.1% of real code. It has its own lane.

The scoreboard's effects table (bench/RESULTS.md, "Ranked remaining
losses") puts the instructions recoverable by matching the best reference in
every family at 31% (its weighted column), or 44% from real code's shares
alone: 1.4-1.8x. The rest of the 2.6x is in host code, Wasmtime's runtime
and families the table does not attribute (25% of `tooling-acorn`'s samples
are outside Wasm). So parity needs R2, R3 and R4 together, plus R1 for
Bowser. No single change gets there.

## Plan

### Phase 0: spike (go/no-go)

Three questions, each with a number that stops the project if missed:

1. **Dispatch and handlers.** Add about 20 opcodes to the runtime:
   - registers, constants, compare-and-jump, return;
   - named get and set through the `_at` helpers, with cells;
   - add through the existing helper;
   - calls through `fs_call_scalar*`.

   Run hand-assembled bytecode for the `op-costs.py` cases (no bytecode
   compiler is needed yet), in both dispatch forms. **Stop** if dispatch
   costs more than 15 instructions per operation, or if `read_own` and
   `call_method` cost more than 1.5x V8 jitless.
2. **Bytecode compiler throughput.** Scope analysis and emission for all of
   `base.js`, with unsupported constructs emitted as a placeholder
   operation. Measure milliseconds against parse time, with boa and with
   oxc's parser (tsrs, the TypeScript frontend, already comes from the oxc
   project). **Stop** if
   emission takes more than half the parse time, about 0.3 s for `base.js`.
3. **Two tiers in one program.** Interpreted and compiled functions calling
   each other both ways, shared Scope layouts, healing through the
   descriptor, and exceptions crossing tiers. Add `tests/js` cases, plus
   Test262's `language/expressions` and `language/statements` cases that
   the subset covers, at threshold `inf` and `2`.

### Phase 1: tier 0 for the ES5 core

Bindings, objects, arrays, calls, closures, control flow, exceptions,
`arguments`. Everything else is compiled eagerly through tier 1, as lazy
selection does now. Opt-in with `run --tiered`. Measured:
- source to first statement on the YouTube page and Octane;
- cached and first visits (`bench.py page`);
- Test262 at the three thresholds.

### Phase 2: coverage

Classes, destructuring, spread, template literals, then generators, async
functions and async generators (with heap frames), then `with` and direct
`eval`. Interpret `eval` and `new Function` code.

### Phase 3: tiering policy

- Thresholds, and background compiles in Bowser's worker.
- Native cache entries per hot function.
- Profile-guided eager compiles.
- A decision on on-stack replacement, from measurements of time spent in
  long loops in tier 0.

### Alongside

- R1 is a decision, not engineering.
- R2 and R3 are independent of tier 0 and benefit both tiers. They belong to
  the object-model and number lanes.
- R4 waits for phase 3, since it needs tier 1 to compile only hot code.

## What this means for current work

If tier 0 goes ahead, tier 1 compiles a fraction of today's code and does
so off the critical path. Making compile passes faster then matters less,
and the run-time work in part 2 matters more. Items still worth doing for
tier 1's background cost are shared per-arity adapters, fuel, and
per-function parallelism.

## Decisions for the user

- Run phase 0?
- Bowser: run first visits and uncached scripts on tier 0 instead of
  QuickJS (once tier 0 is complete enough)?
- Fuel in Bowser: epochs for tier 1, interpreter counting for tier 0?
- The perf gate's compile metric for a tiered mode.
- The parser for tier 0: boa (0.59 s of `base.js`) or oxc.

## Reproducing

```sh
F=/data/ferro-agents/trunk/target/release/ferroscript
bench/objects/op-costs.py --ferro $F
# compile phases, one CPU (DOM shim + base.js as the benchmark lane assembles it)
cat /data/ferro-agents/bench/youtube/dom-shim.js /data/ferro-agents/bench/youtube/base.js > base-page.js
FERROSCRIPT_COMPILER_THREADS=1 FERROSCRIPT_TIMINGS=1 perf stat -e instructions:u \
  taskset -c 6 $F compile base-page.js --link runtime -o base.wasm
# compile and Wasmtime's quick tier, from a cache holding only the runtime
FERROSCRIPT_QUICK_UNITS=1 RAYON_NUM_THREADS=1 FERROSCRIPT_COMPILER_THREADS=1 FERROSCRIPT_TIMINGS=1 \
  perf stat -e instructions:u taskset -c 6 $F run base-page.js
# V8's bytecode compile: vm.Script on the file's text, with and without --no-lazy
node --jitless --no-lazy -e "const t=require('fs').readFileSync(process.argv[1],'utf8');let a=process.hrtime.bigint();new (require('vm').Script)(t);console.log(Number(process.hrtime.bigint()-a)/1e6,'ms')" /data/ferro-agents/bench/youtube/base.js
```

## Phase 0 results (2026-11-04)

**No-go for phase 1 under the stated criteria.** Both dispatch forms exceed
15 instructions/op, and even the best measured own read exceeds 1.5x V8
jitless. The stop is a performance result, not a claim that two tiers cannot
share the heap. The threshold-driven integration experiment remains undone.
Only opt-in measurement tools are mergeable from this spike.

### Configuration and scope of evidence

Measurement base: `0dccf5f486fa35b725b3d78432f92c358298d1d5`.
The initial `git merge test262/trunk` was already up to date. Trunk advanced
during the handoff audit; `328ad430271bda27eebdf408ef8aff8dedd8e1e7`
(Wasm function cache) was subsequently merged as `95dddea4`. The original
spike counts below remain labeled with their measured base; post-merge
gates are recorded separately. Release probes, vendored
Wasmtime 50/Cranelift, generational GC, full runtime optimization/inlining,
no fuel, epochs enabled unless explicitly stated. Primary measurements use
`perf stat -e instructions:u`, three samples. The interpreter's acknowledged
perf FIFO window includes only the warmed guest entry; compilation,
instantiation, runtime startup, fixture creation, cache warming, result checks
and printing are outside it. Subtract the zero-entry count, then subtract
that interpreter's empty loop. No-op dispatch divides eight extra dispatched
no-ops per iteration by eight. The empty loop itself dispatches the fused
integer back-edge opcode; these are not eight JS-level empty loops.

CPUs 12/13 for the original operation/frontend measurements; controlled
follow-up probes use 14/15 to leave 12/13 to the Zoo gate. This host is shared;
instructions are primary, wall times indicative. Node 26.13.0 `--jitless` is
the V8 reference. QuickJS uses the existing `scripts/bench.py` `qjs-wasm`
setup and a release `qjs-wasm-host`, no fuel. Its Wasm is copied to a private
temporary directory before warming its native cache; shared tools are never
modified. Source identities, raw counts, repeats and artifact sizes are in
[tier0-measurements.json](tier0-measurements.json).

The twenty handlers live beside the **real runtime helpers**, inserted into
the final WAT of an example artifact. They are not mock Rust/host handlers.
`bench/tier0/dispatch.py` generates the same handlers as either one
`loop`/`br_table` function or twenty functions ending in
`return_call_indirect`. Instructions are fixed sixteen-byte records in
linear memory, with register/name/site operands loaded at runtime. This
isolates dispatch before pursuing the proposed compact encoding. Each named
operation has a private 24-byte `_at` cell. Numbers use the existing boxes
and `$add`; calls use `fs_call_scalar1`. The opcode inventory includes
loads/stores, constants, moves, jumps/back-edge, return, named get/set/method,
add, call, immediate values, strict equality, throw and Scope lookup.

The hand programs exercise the performance-critical subset below. They do
not implement every case's complete JS setup/control semantics: the fixture
supplies objects, closures and constants, and the loop counter is an unboxed
interpreter control register. Unsupported reference-table cases were not
hand-assembled after the dispatch/read stop was established. No language
coverage percentage is inferred from these microbenchmarks.

### 1. Dispatch and handlers: no-go

Instructions per operation, empty loop subtracted except for the first row.
"Locals" is an eight-reference frame with `br_table` indexed register access;
threaded handlers pass those eight references explicitly. An earlier chain
of selects/conditional writes was replaced with switches before recording
these local-frame results.

| Operation | Loop / GC array | Loop / table | Loop / locals | Tail / GC array | Tail / table | Tail / locals |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty loop, not subtracted | 28 | 28 | 45 | 66 | 66 | 102 |
| Dispatch, per no-op | **24** | **23** | **39** | **54** | **54** | **91** |
| Register load + store | 83 | 65 | 98 | 152 | 127 | 222 |
| Own read + result register store | **150** | **133** | 165 | 221 | 201 | 289 |
| Own write | 209 | 196 | 229 | 279 | 261 | 336 |
| Scalar call + result register store | 264 | 237 | 291 | 368 | 333 | 468 |
| Method read/call + result register stores | **448** | **404** | 489 | 624 | 566 | 790 |
| Named boxed-double read + add + store | 326.17 | 303.15 | 354.16 | 436.17 | 408.16 | 534.16 |

The fresh reference measurements below use all seventeen original JS
workloads, cached compiled units, N=1,000,000 minus zero, then empty loop,
best of three process counts. Interpreter rows above include its extra
register traffic and opcode dispatch: that overhead must not be subtracted
again when applying the go/no-go limit.

| JS operation | Compiled Ferro | V8 jitless | QuickJS-NG in Wasm |
| --- | ---: | ---: | ---: |
| Empty loop, not subtracted | 32.00 | 134.16 | 312.01 |
| Own read, local receiver | 83.02 | 47.15 | 223.00 |
| Own write | 187.01 | 79.30 | 147.00 |
| Inherited read | 220.02 | 81.09 | 262.00 |
| Four-shape read | 317.52 | 206.51 | 380.00 |
| Direct call | 61.02 | 185.63 | 568.00 |
| Method call | 222.02 | 229.31 | 658.01 |
| Literal, with GC | 1036.03 | 733.83 | 1983.89 |
| Array element read | 143.01 | 125.53 | 286.00 |
| Boxed-double property + add | 149.03 | 158.67 | 316.00 |
| String equality | 196.02 | 90.62 | 397.00 |
| String concatenation/length | 1606.34 | 569.79 | 1716.34 |
| Map get with built string key | 2571.72 | 1127.96 | 2437.46 |
| Top-level const read | 255.02 | 83.95 | 255.00 |
| Top-level var read | 114.02 | 72.11 | 269.00 |
| Captured const read | 99.02 | 83.14 | 228.00 |
| Captured function call | 136.02 | 202.76 | 572.01 |

Best measured interpreter (loop/table): own read **2.82x V8** (limit 1.5x),
method call **1.76x V8** (limit 1.5x). Against QuickJS Wasm it saves 40.4%
and 38.6% respectively, but own writes are 33.3% more expensive and boxed
addition only 4.1% cheaper. This is not evidence of winning a first page
visit overall. The add handler materializes the existing Number result outside
the shared small-integer pool; compiled numeric locals can keep that result
unboxed. The boxed-double row includes collection costs, not only dispatch. A compiled caller of a known callee also benefits from the
existing guarded direct-call optimization that a bytecode scalar call lacks.

Epochs account for part, not all, of the dispatch cost. Recompiling the same
probe with epochs disabled gives loop/array **19**, loop/table **17**, and
threaded/array or table **49** instructions/no-op. Loop/table own read is
112 and method call 327 in that configuration. Even this configuration
misses the 15-instruction dispatch limit and the own-read limit; removing
interruption is not a sufficient fix.

### Register storage, call frames and GC spills

All probes use eight slots and retain no per-call allocation. Heap/table
frames are reused; the frame-cost experiment initializes eight slots and
clears eight slots on return. Pair it with an otherwise identical entry
that calls the same bytecode without the initialization/clear work. The
extra cost below is that pair's difference; totals include the empty callee,
its dispatch/return and the outer counting loop.

| Storage | Load/store pair, loop | Per-call total, loop | Extra init/clear, loop | Per-call total, tail | Extra init/clear, tail |
| --- | ---: | ---: | ---: | ---: | ---: |
| GC `[mut anyref]` | 83 | 363 | 205 | 412 | 207 |
| Wasm `anyref` table | 65 | 227 | 77 | 294 | 99 |
| Eight Wasm reference locals | 98 | 238 | 0 | 310 | 0 |

The same loop/array probe with mark-compact (identical GC layout, no card
barrier) costs **77** instructions for the load/store pair and **310** per
initialized/cleared call, versus **83 / 363** with generational. The table
stays **65 / 227**. Thus the measured card-mark-related difference is six
instructions for that load/store pair and 53 per sixteen-store frame, not
the whole heap-array/table gap. The remaining gap includes array checks,
addressing and helper/register effects.

A table removes the generational card mark and GC-array address/bounds work,
but retains table bounds checks. Its references remain collector-visible.
Raw references in ordinary linear memory were **not** tried: they are not
roots and become stale after a moving collection. A new collector root
region would be an ABI/collector feature, not a safe alternative storage
choice already available to the interpreter.

An eight-element GC reference array occupies 48 bytes (16-byte array/header
and eight four-byte references); table element backing storage is 32 bytes,
plus the table object/capacity metadata. Native locals also need spill slots
at safepoints; they are not eight free roots. These are layout facts, not
measured per-page RSS savings. A production table stack must grow with a
bound, restore windows on exceptions/reentry, clear popped slots, and
release/shrink excess capacity. Tables are scanned as roots; large reserved
capacities can trade barrier savings for tracing cost. The probe's scratch
window and eight initialization globals are fixed and live for one Store;
the heap/table implementation deliberately does not promise recursive frame
isolation. No large-frame/concurrent-store memory claim is made.

`bench/tier0/spills.py` reads the actual four-byte GC stack-map entries in
Cranelift CLIF. With module inlining disabled to expose the direct handler
calls, the loop's heap/table frame has **one** explicit GC spill slot;
the local frame has **nine**. Direct named get, method get, add and scalar
call preserve **0 / 8** references (heap-or-table / locals); named set
preserves **1 / 9** because the accumulator remains live. The entry and
loop epoch slow calls preserve **1 / 9**. Each live reference needs a store
and reload; these counts exclude ordinary register-allocation spills.

With full inlining, the GC-array loop has fourteen explicit slots across
all paths. Inlined scalar-call/protocol/epoch slow paths have stack maps
with up to seven references. The warmed fast path does not execute every
slow call or all fourteen spills on every operation. The no-inlining
numbers are diagnostic, not a substitute for the optimized instruction
measurements above.

The non-collecting proof in `docs/compile-calls.md` cannot make the central
helpers non-collecting: named get/set/method may miss, allocate or reenter
JS; add can coerce/allocate; scalar calls dispatch indirectly into arbitrary
JS; boxing can allocate. The loop and threaded dispatcher also fail the
proof's loop/indirect-call whitelist. A zero-entry stack map on a call with
no caller references live does **not** prove its callee non-collecting.
Splitting a non-collecting cache-hit probe from its allocating miss could
help local frames, but needs a separate runtime experiment and miss tests.

Three independent child-process RSS samples separate resident memory from
instruction/allocation traffic. Runtime peaks include native deserialization,
instantiation and warmup; parser peaks exclude source reading in the timing
window but include source/AST memory in RSS. They do not include compiling
the precompiled runtime into native code.

| Process | Peak RSS MiB, range of three |
| --- | ---: |
| Boa syntax + scopes + emission | 214.20–214.28 |
| tsrs parse | 47.78–47.84 |
| oxc parse | 48.31–48.36 |
| Loop / GC-array runtime probe | 13.33–14.15 |
| Loop / table runtime probe | 13.15–14.17 |
| Loop / local-frame runtime probe | 13.85–14.12 |

The tiny frame representations produce **no demonstrated RSS reduction** at
this process floor. The artifact-size records include the complete runtime
native code and metadata, not just the dispatcher's text. Bytecode is placed
at 2 MiB in a 34-page linear memory for isolation in this spike, copied from
a passive segment during fixture initialization. An initial active segment
forced Wasmtime's serialized memory image to include a 1.7 MiB zero gap;
that accidental representation cost was removed. Unused address space is
not evidence of touched resident pages. `memory.py` records each
child separately so a previous process's RSS maximum cannot contaminate a
later result.

The complete skeleton serialized artifact is 8,453,728 bytes, with 6,082,560
bytes of native `.text`. The final loop/array probe is 8,466,496 bytes with
6,090,752 bytes of `.text`: **8 KiB extra native text**, and 12,768 extra
artifact bytes including data/metadata. The original active-segment version
was 10,256,368 bytes; moving to passive initialization removed **1,789,872
artifact bytes**. Whole-example preparation (WAT parsing, Wasmtime compilation
and serialization) peaked at about 156 MiB; that is a separate process from
the roughly 14 MiB execution probes.


### 2. Bytecode frontend throughput: provisional go, parser choice separated

Input: **2,668,101 bytes**, complete `dom-shim.js` and `base.js` parsed as
separate classic scripts with a shared Boa interner. All three parsers
accept the complete input without diagnostics. Three release samples:

| Phase | Instructions, median | Wall ms, median |
| --- | ---: | ---: |
| Boa syntax | 3,042,337,649 | 1439.91 |
| Boa scope analysis | 495,465,959 | 315.31 |
| Postorder placeholder emission | 47,133,422 | 53.04 |
| tsrs plain-JS parse | 417,138,026 | 140.96 |
| oxc 0.157.0 plain-JS parse | 206,019,246 | 119.73 |

Scope plus emission is **542,599,381 instructions**, 17.8% of Boa syntax's
instructions, and about **368 ms**, 25.6% of syntax's wall time. It is below
the half-parse stop. The initial CPU-13 sample group measured 183 ms against
840 ms syntax; the final CPU-14 group was slower for every parser on this
shared host. The final wall result exceeds the historical approximate
300 ms expectation, without exceeding half of its measured parse time. Wall medians above
come from the corresponding phase's sample group; unrelated phase times
from a different process are not additional samples of that row.

The emitter visits **525,381 expressions and 15,600 function bodies**,
including descendants of unsupported expressions; **98,288 expressions**
receive placeholder opcodes. It writes **2,704,905 bytes** into a Vec with
**2,751,479 bytes** capacity. Pre-sizing from source length (with geometric
growth as fallback) reduced capacity from 4,194,304 by **1,442,825 bytes
(34.4%)** and emission instructions from 47,270,695 to 47,133,422 (-0.29%).
tsrs consumes its input String instead of cloning it before its arena copy;
that saved 126,307 parse instructions (-0.03%). This is a throughput/sizing IR, **not executable
bytecode**: it emits symbolic operands and placeholder operator forms, and
has no complete register allocator, branch fixups, constant-pool materializer
or JAWSM Scope-layout replay. Accordingly the throughput question is a
provisional go for this measured work, not validation of a complete emitter.
The allocation and extra capacity are temporary and released with the probe;
the AST/source/interner and parser allocations dominate this measurement.

oxc parses with **14.77x fewer instructions than Boa syntax**, and 2.02x
fewer than tsrs. tsrs is a TypeScript compiler port maintained by the oxc
project; it is not oxc's JavaScript parser. The independent pinned probe
crate keeps oxc and its lockfile out of Ferroscript's production dependency
graph. oxc syntax alone does not supply the early-error/scope/layout work
that Boa's subsequent phase performs. Do not add oxc's parse time to the
Boa scope time and call that a measured working frontend, or translate its
AST back to Boa without measuring that conversion.

### 3. Two tiers: not validated; no-go for deployment

The benchmark fixture's compiled scalar body enters the hand interpreter,
and its call handler invokes a real compiled JS identity function through
`fs_call_scalar1`, in the same realm and heap. Those numeric result checks
pass for both dispatch forms and all three register representations.
This is only a narrow calling-boundary check. Patching a fixture after
shipping passes also does not establish correct plain/protocol marking for
arbitrary interpreted bodies or reflective calls.

**Zero threshold-driven Test262 variants were run.** There is no shipping
`--tiered`/`FERROSCRIPT_TIER_THRESHOLD` implementation in this branch. No
claim is made for descriptor healing, independently emitted shared Scope
layouts, recursive register windows, interpreter catch tables, or exceptions
crossing those frames. No `tests/js` tier regression was added that would
merely exercise compiled fallback while pretending to exercise tier 0.
The dispatch/read stop was reached before constructing that second execution
path. These requirements remain a mandatory phase-0 gate if the design is
revisited; the ordinary Test262 run below does not stand in for them.

### Recommendation and reproduction

Do **not** start ES5 phase 1 against the current thresholds. If a subsequent
phase-0 redesign earns another trial, use the loop dispatcher, a bounded
collector-visible table register stack (clear popped windows), and evaluate
an emitter directly over oxc's AST with its own validated scope/layout pass.
The measured preference is comparative, not a production design approval.
Keep local-reference specialization for truly static small-frame accesses
only if it beats indexed table access with real safepoints. Do not choose
tail-call threading on the assumption that a Wasm tail call is a native
computed jump.

The next experiment should first reduce the **17 instruction/op best measured
result without epochs** and the **112 instruction own read** (loop/table),
then repeat with interruption and real frames. Cache-hit helper splitting,
superinstructions and a more compact decode may be candidates; this spike
has not measured their benefit. The deferred mixed-tier/threshold exception
and Scope tests must pass before calling the architecture viable.

Build only through `scripts/agent-cargo.sh`. Its build command fixes the
`test262` profile; for the requested release probes use its `rustc --release`
passthrough, a host-wide build-slot lock, four jobs, and a private
`--target-dir` inside this worktree. No wrapper/target environment variables
or agent scripts were changed. Representative commands:

```sh
scripts/agent-cargo.sh build --example tier0_probe --example tier0_frontend
# Release equivalent, under a build-slot lock:
scripts/agent-cargo.sh rustc --release --locked --offline \
  --target-dir target/tier0-base-release --example tier0_probe
python3 bench/tier0/measure.py \
  --probe target/tier0-base-release/release/examples/tier0_probe
python3 bench/tier0/frontend-measure.py \
  --probe target/tier0-base-release/release/examples/tier0_frontend \
  --oxc target/tier0-oxc-build/release/tier0-oxc-probe \
  --output target/tier0/frontend.json \
  /data/ferro-agents/bench/youtube/dom-shim.js \
  /data/ferro-agents/bench/youtube/base.js
python3 bench/objects/op-costs.py \
  --ferro target/tier0-base-release/release/ferroscript \
  --node target/tools/node-v26.13.0/bin/node \
  --qjs-wasm-host target/tier0-qjs-release/release/qjs-wasm-host \
  --cpu 12 --iterations 1000000 --json target/tier0/op-costs.json
```

`PROBE_EPOCH=0` and `FERROSCRIPT_GC=mark-compact` are controlled follow-ups;
`PROBE_INLINING=0 PROBE_CLIF=DIR` exposes handler call stack maps when
preparing artifacts. `prepare`/`run` accept only trusted same-build native
artifacts produced by this local example. Measurements and artifacts stay
under `target/tier0/`; no native artifact is committed.

### Gates and handoff

The spike's measurements above are on `0dccf5f4`. Before handoff, trunk
advanced and **`328ad430271bda27eebdf408ef8aff8dedd8e1e7` was merged** as
`95dddea4`. The full requested validation was rerun after that merge.
`src`, `vendor`, `crates`, `Cargo.toml` and `Cargo.lock` have no lane changes
relative to that trunk revision. The new reference and candidate release
builds use separate private target directories inside this worktree; their
production source is identical to that trunk revision.

* The post-merge `FERROSCRIPT_JS_VARIANTS=default,unoptimized` selection
  passes: **584 JS variants**, **294 library tests**, 15 ignored; CLI 12,
  buffers 5, benchmark 4, retained 6, pipeline 9, modules 20. The pre-merge
  library count was 281; the added cache tests came from trunk.
* Post-merge shipping and unoptimized Test262 stratified samples each ran
  **2,072 variants: 2,069 pass**, with **zero passing-to-nonpassing
  regressions** against the `328ad430` trunk ledger. The existing sloppy
  `tco-non-eval-with.js` failure remains. Both variants of
  `language/comments/S7.4_A5.js` already crash on trunk; the optimized sample
  timed out instead, and the unoptimized sample crashed. No threshold-mode
  conformance claim is included. Both pre- and post-merge shipping evidence
  were recorded with `scripts/test262-progress.py record` in new files.
* `python3 scripts/agents.py check --path .`, Python syntax compilation,
  and `git diff --check` pass. The final sixty dispatch/storage/case
  configurations complete with numeric output assertions; direct-call rows
  additionally use the corrected missing-receiver follow-up. Those probe
  checks supplement, rather than extend, JS conformance coverage.
* The post-merge release Zoo gate uses CPUs 12/13, `--repetitions 1`, seven
  compile samples, 5% score and 15% compile limits. Every compile,
  instruction and size check passed: runtime instruction changes are within
  **0.0025%**, maximum compile-time growth **4.26%**, and all emitted Wasm
  sizes/hashes are identical. The strict score gate remains **red**:
  Raytrace **-33.80%**, Splay **-12.70%**. Reference and candidate CLI
  binaries themselves have the same SHA-256,
  `acc5870cf18a9f2bc7da24099aa060034ae957b509a5aabd068bd4284e13aabf`.
  This establishes measurement variation with identical code, but the gate
  is not waived or reported as passing.

Three pre-merge release attempts also failed strict wall-clock limits while
comparing byte-identical binaries; their raw results remain in the measurement
file. The last pre-merge attempt passed compile/instruction/size checks but
failed Raytrace -16.24%, Navier–Stokes -32.76%, crypto -9.30%. Its CLI hash
was `351d5caa88d75495c90e1845f63bfdce087b7d5c3d52c526beaefd8c24373bcb`.
These historical gates are separate from the final post-merge comparison.

Merge candidates from this lane are the opt-in examples, benchmark tools and
this evidence. The lane adds no production interpreter, new default
dependency, environment switch or altered default runtime output. The strict
score gate needs a quiet-host rerun before a gated handoff can be called
clear. Phase 1 and two-tier conformance remain unapproved by the measured
stop decision.

## Phase 1 checkpoint (2026-11-04)

The user replaced the phase-0 dispatch stop with three acceptance gates:
correctness across tiers at thresholds 0, `inf`, and 2; a complete cold
YouTube base-page load within 2 seconds on one CPU; and tiered Zoo steady
execution within 5% of eager execution by instructions. The phase-0 no-go
above remains the historical result under its original limits. This checkpoint
starts integration under the new gate; it does **not** complete ES5 phase 1.

### Executable scope

`run --tiered file.js` is opt-in. `FERROSCRIPT_TIER_THRESHOLD` accepts an
unsigned integer or `inf`; the flag defaults to 1000. Setting the variable
also enables the in-process unit path used by Test262. Zero selects eager
bodies. The existing whole-module compiler, `compile`, modules, pages, dynamic
`eval`/Function units and default execution retain their existing policies.
`--tiered` currently supports the same single classic-script inputs as `--lazy`.

The oxc 0.157.0 emitter produces executable compact accumulator/register
bytecode directly from a supported ordinary function's AST. Supported bodies
have simple unique parameters, `var` declarations, expressions, return and
throw; expressions include numbers, booleans, null, `this`, binding reads and
assignments, named reads with private 24-byte property cells, arithmetic
(`+ - * / %`), strict equality, and calls with up to four arguments. Calls
preserve method receivers, evaluation order and missing arguments. Captured
bindings use the existing Scope name lookup, including its TDZ/const checks.
Free-name assignments resolve a nullable Scope reference before RHS effects,
then use the existing PutValue helper; that reference lives in a register.
A flat var/parameter binder hoists locals; this is not an oxc semantic/scope
analysis for arbitrary JavaScript.

Selection rejects an entire unsupported body, including unreachable syntax,
and continues looking for supported children in the eagerly compiled parent.
Nested closure creation, loops, branches, object/array literals, strings,
computed properties, `try`/`catch`/`finally`, `arguments`, duplicate/default/rest
parameters and other syntax remain eager. In particular, the top level is
still compiled. Boa still parses/checks the entire unit and supplies the
existing conservative lazy selection and Scope retention. oxc reparses each
candidate's source range; no AST conversion to Boa is introduced. Replacing
the main parse and emitting top-level/control-flow/object bytecode are required
before this can deliver the page-load goal.

The interpreter lives in the precompiled runtime and uses `loop`/`br_table`.
Registers occupy recursive windows of an initially empty Wasm `anyref` table,
grown geometrically to at most 65,536 references. A JS throw or generator-return
exception crosses a structured handler that clears the frame and rethrows;
normal returns clear the frame too. Calls use the existing scalar frontend
when enabled; the unoptimized fallback materializes a JSArgs. The call budget
uses the existing protocol and landing-pad restoration. There is no second
host call protocol, per-op host crossing or per-frame GC array.

An entry counter lives in each bytecode header. Threshold 2 interprets the
first entry and compiles before the second; `inf` never requests a native body.
A finite threshold enters the existing in-process lazy batch compiler, with
one function per default batch. Its descriptor installation heals existing
closures; the existing shared factory gives later closures installed code.
There are no back-edge counters yet because loops are eager, and no OSR.
Tier policy participates in lazy/native cache identity; an eager/lazy artifact
cannot satisfy a tiered cache lookup with a different threshold.

### Cost and retention audit

Interpreter work is per cold operation and entry; bytecode preparation is once
per selected function. Names are interned once per function and resolved to
canonical runtime keys once per unique name, then integer fixups patch the
bytecode. The emitter reserves the header in its original Vec and transfers
that allocation into the unit's raw data: it does not clone bytecode into a
second header/code buffer, intern mutable headers as strings, or retain oxc
ASTs. Each candidate's parse arena and source wrapper die after emission.
Unsupported candidate arenas/partially emitted code die immediately.

Duplicate stubs for one parsed body share its bytecode/header and site cells.
A header is 16 bytes, the directory 4 bytes per emitted stub, and registers
use 4-byte table elements on this Wasmtime build. Opcodes have no record
padding; register operands are u16 and addresses u32. Each named-read cell is
24 mutable bytes within its bytecode. Headers/bytecode/cells are copied into
linear memory with the existing passive unit data and remain for the unit's
lifetime, including after tier-up. There is no new descriptor mirror, cache,
queue or guest wrapper object. `LazyOptions` grows 48 to 56 bytes on this
64-bit host; `Program` remains 176 bytes.

Zero initial table capacity avoids backing storage when tiering is unused.
Popped references are cleared even across nested/reentrant JS exceptions.
Wasm tables cannot shrink: high-water backing capacity, at most 256 KiB plus
metadata, remains until Store teardown and is scanned as roots. Native traps
cannot be caught by guest EH; the CLI destroys the Store on failure. Reusing
an embedding Store after an unhandled native trap needs a host reset policy
before tiering can be offered as a general embedding API. Captured lookups
still walk Scope storage; numeric results outside the shared small-number
pool still box; unoptimized calls still allocate argument arrays. These costs
are not claims of lower RSS. The extra runtime native-code size and end-to-end
memory need measurement alongside the page timing.

### Validation and gate receipt

The implementation checkpoint is `cb82a8df`; `git merge test262/trunk` reported
already up to date at `328ad430`. Final gate measurements and subsequent
corrections are recorded below before handoff.

The corrected executable source is **`8c4a7af3`**. The full threshold-mode
corpus found three issues beyond the initial boundary fixtures: duplicated
stubs for one source body, nested scalar calls exposing stale unused argument
slots, and resolving assignment references after RHS side effects. Bytecode
and its counter/cells are now shared for duplicate stubs; scalar calls clear
only their unused slots with `table.fill`; free-name assignments save the
resolved nullable Scope before evaluating the RHS. The cache policy family is
versioned for the revised bytecode. The corpus host enables shared memory,
as the CLI does, so the Atomics fixtures exercise their ordinary host support.

The final source was merged with `test262/trunk` again (`Already up to date`,
`328ad430271bda27eebdf408ef8aff8dedd8e1e7`) before the final gate:

* The exact selected Rust/JS merge command passes: library **295**, with 16
  intentional ignores; JS **588/588** (294 files, default and unoptimized);
  pipeline 9, retained 6, buffers 5, modules 20, CLI 12, benchmark 4.
* The linked-unit JS corpus passes **588/588** at each of `inf` and `2`.
  `inf` records **357,636 interpreter entries and zero compilations**;
  `2` records **1,540 interpreter entries and 996 compilations**. The check
  asserts that register windows are empty after every script and compares
  exact `.stdout` files. Ordinary whole-module regressions alone would not
  establish interpreter coverage.
* Shipping stratified Test262 at thresholds **0, inf and 2** and ordinary
  shipping/unoptimized samples each run **2,072 variants**, with **2,069
  passing** and the **same passing set**. There are zero passing-to-nonpassing
  changes against the `328ad430` ledger. Sloppy `tco-non-eval-with.js` already
  fails; both variants of `language/comments/S7.4_A5.js` already crash on
  trunk (the shipping runs time out instead). Shipping measurements were
  recorded only through `scripts/test262-progress.py record` in new files.
* `scripts/agents.py check --path .`, Python syntax compilation, and
  `git diff --check` pass. The production source remains fixed during these
  final runs. An intermediate gate overlapped a same-worktree rebuild and
  reported missing spawned-self executables/cache misses; that run is not
  the passing final gate. Earlier corpus failures are retained in the receipt.

**Correctness gate: checkpoint passes; full ES5 gate remains incomplete.**
The boundary fixtures prove healing, compiled owners' Scope storage shared
with interpreted closures, exceptions crossing both ways, reentry/GC and
reflection. Interpreted creation of captured scopes/closures, handler tables,
`arguments` and the exhaustive requested ES5-directory matrix remain undone.
A randomized tier-at-call differential mode is not implemented. Passing eager
fallback cases does not extend interpreter coverage.

**Cold-load gate: fails.** On CPU 10, with
`FERROSCRIPT_COMPILER_THREADS=1`, `RAYON_NUM_THREADS=1`,
`FERROSCRIPT_QUICK_UNITS=1`, and a fresh private cache containing only the
binary's prepared shared runtime, dom-shim + base.js reaches the load-end
marker correctly in every run. Three final process runs:

| Policy | Source-to-load-end seconds | Instructions, median | Process peak RSS range |
| --- | --- | ---: | ---: |
| Eager reference | 15.470, 15.985, 15.600 | 156.600 G | 746–750 MiB |
| Tiered, default threshold 1000 | 22.844, 27.792, 26.507 | 197.105 G | 773–807 MiB |

The tiered median is **26.507 seconds**, versus the **2-second** gate. All
six digests are `object,object,object,undefined`. The current emitter selects
401 stubs on this input (about 40 KiB of headers/bytecode and a 1,604-byte
directory). The large top-level/fallback code still goes through Boa,
lowering, passes and Wasmtime. The lazy bootstrap retains its full native
tier; `FERROSCRIPT_QUICK_UNITS` selects quick native compilation for ordinary
units, not that bootstrap. This policy difference is included in the numbers;
no latency win or isolated emitter slowdown is inferred from the comparison.
An earlier loaded-host series is retained separately in the receipt.

These process peaks include compiler memory and mapped native code. They do
not measure a resident-memory reduction from table registers. The separately
prepared shared runtime grows from **1,469,285 to 1,470,938 Wasm bytes**, and
from **11,870,128 to 11,883,848 serialized native artifact bytes**. Its native
`.text` grows **8,192 bytes** (8,294,400 to 8,302,592). This fixed code cost is
separate from source, live GC data, retained table capacity and cold compiler
peaks above. The existing program registry remains bounded to 256 programs
and 64 MiB of convenience-cache weight; live Artifact/Store owners pin their
own descriptors/source.

**Steady-state instruction gate: passes at threshold 2.** The release probe
runs the exact Zoo RNG/setup/run/teardown drivers from `perf-gate.py`, warms
twice before an acknowledged perf FIFO window, then subtracts a separately
warmed zero-iteration driver. Three fresh processes per policy/driver, median
instructions, one CPU and an 8-MiB initial heap. All windows assert zero host
compilations; tiered warmup records 3–24 real compilations per workload. Both
policies link against the same current shared runtime: eager compiles every
function, tiered compiles supported functions at threshold 2. This is linked
unit steady execution, not whole-module execution or cold latency.

| Zoo | Eager instructions | Tiered instructions | Change | Eager / tiered wall score |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 1,836,992,608 | 1,839,732,605 | +0.149% | 3367 / 3108 |
| Richards | 1,279,654,649 | 1,281,118,018 | +0.114% | 1885 / 1899 |
| Navier-Stokes | 2,139,108,394 | 2,136,228,476 | −0.135% | 5112 / 5227 |
| DeltaBlue | 1,574,094,674 | 1,598,722,679 | **+1.565%** | 1909 / 1876 |
| Splay | 1,763,416,863 | 1,764,076,111 | +0.037% | 5533 / 5167 |
| Crypto | 1,214,160,259 | 1,214,144,650 | −0.001% | 2274 / 2242 |

Scores are single ordinary CLI Zoo runs in each policy, reported alongside
rather than substituted for instruction counts. RayTrace and Splay's scores
fall 7.7% and 6.6% on this host despite the small instruction deltas; the user
specified the 5% tiered gate on instructions. The earlier un-subtracted guest
windows and all raw repeats are retained, not used instead of the final
setup-subtracted counts.

Reproduction uses only the worktree's agent wrapper for builds, with release
`rustc --release --target-dir ...` passthrough under a host build-slot lock:

```sh
# Release CLI and example in a private target directory, as in Phase 0.
# Counter windows exclude runtime preparation, unit/native compilation and warmup.
python3 bench/tier0/steady.py \
  --probe target/tier0-candidate/release/examples/tier0_steady \
  --cli target/tier0-candidate/release/ferroscript --cpu 10 --repetitions 3 \
  --output target/tier0-steady-net.json
python3 bench/tier0/e2e.py \
  --reference target/tier0-reference/release/ferroscript \
  --candidate target/tier0-candidate/release/ferroscript \
  --cpu 10 --repetitions 3 --work target/tier0-corrected-e2e
FERROSCRIPT_TIER_THRESHOLD=inf scripts/agent-cargo.sh test --lib -- \
  tier0::tests::tier0_js_corpus --ignored --nocapture
# Repeat with FERROSCRIPT_TIER_THRESHOLD=2.
```

The next checkpoint must emit control flow, objects/arrays and captured Scope
creation from one whole-script oxc parse, then add interpreter catch tables
and `arguments`. The giant eager fallback must be addressed before claiming
the 2-second goal; completing leaf functions alone cannot remove its native
compile. Full ES5-directory three-threshold conformance and randomized tier
schedules remain required before declaring phase 1 complete. The current
checkpoint is deliberately opt-in; phase 1 as a whole is not ready.

The **final ordinary release Zoo merge gate passes** on CPUs 10/11, one score
repetition, seven compile samples, with the user's stricter 5% score and 15%
compile-time limits (including 5% for byte-identical outputs). All seven Wasm
hashes/sizes match the reference exactly. Runtime instruction deltas range
−0.00034% to +0.00469%; compile instructions grow at most **0.513%**, maximum
compile CPU growth is **0.477%**, worst score change **−2.013%**, and string
append scaling is **3.99975**. No gate script or budget was weakened.

Both earlier attempts used three compile samples and the same strict budgets.
One failed RayTrace score (−6.419%), the next Richards compile CPU (+15.612%).
Their output hashes are also identical and instruction counts within 0.005%.
They remain in the receipt; the final quieter-host rerun increases the number
of compile samples, retains one score repetition, and passes every check.
The CLI executable itself grows 712,792 bytes (88,824,192 to 89,536,984), with
468,736 additional host `.text` bytes including the Rust frontend. That is
separate from the 8-KiB guest runtime `.text` increase and unchanged ordinary
whole-module Wasm outputs.

This opt-in leaf-function checkpoint is mergeable under the ordinary gate.
It is **not** completion of phase 1: the cold-load gate is red and the full
ES5 coverage/conformance gate is incomplete. No default-policy change or
promotion to a general embedding tier is proposed. The
[verification receipt](benchmarks/tier0-phase1-2026-11-04.json) includes final
and intermediate measurements, binary/source identities, all standard Zoo
scores, the threshold-mode corpus counts and the four shipping sample records.

### Phase 1 continuation: whole-script scopes, control flow, objects and arguments

This is a **partial, opt-in checkpoint**, verified at production revision
`8dfd19b2` after merging `test262/trunk` at `917ec7f4`. It expands the
interpreter substantially and passes the ordinary merge gate. It does not
complete Phase 1: interpreted closure creation and exception handlers remain
missing, and the cold-load gate is still red. Full receipts, passing-set
hashes, source/binary identities, repetitions and failed attempts are in the
[continuation receipt](benchmarks/tier0-phase1-continuation-2026-11-04.json).

One oxc parse and semantic scope pass now handles each classic script. Local
registers resolve through oxc symbol/reference IDs. The AST and semantic arena
are dropped before Boa validates/parses the eager script; bytecode retains no
AST mirror or CFG. Boa still supplies validation, eager fallback and hot-body
reparsing. This removes candidate-by-candidate oxc reparsing, but does not yet
remove whole-script Boa parsing or native lowering of the outer script.

Tier 0 now covers blocks, if/while/do/for, switch, unlabelled break/continue,
conditional/short-circuit/sequence expressions, arithmetic/comparisons/bitwise
and unary operations, updates and compound references, UTF-16 strings,
object/array literals, computed and named properties, calls and eligible
methods/IIFEs. Fresh literal elements use CreateDataProperty, so inherited
index setters cannot intercept them. Objects create own properties and retain
the special noncomputed prototype setter. Array holes and method receivers are
preserved. Calls through four arguments use the scalar protocol; wider calls
allocate one right-sized JSArgs vector. Unsupported bodies stay eager.

Functions that observe `arguments` create an owned Scope and use canonical
names for parameters/vars. Existing runtime helpers implement mapped sloppy
arguments and strict unmapped arguments, including escape, deletion and native
callback mutation. The mapping is bounded by min(actual, formal count).
Copied parameter roots are cleared once Scope initialization owns them.
Other functions retain register-only local storage. Captured Scope creation
for interpreted factories, special/duplicate parameters and handlers are not
implemented. Native-created closures can run interpreted bodies and heal
through their descriptors; this is not interpreted closure creation.

Entries and backward branches increment counters. There is no OSR: an active
frame finishes interpreting. Strict self-tail calls release their window and
tail-enter the descriptor with a fresh invocation, receiver and arguments.
Transfers and back-edge compilation carry the **active descriptor ID**, not
the first ID in shared bytecode. Hot bodies now use full native optimization;
ordinary lazy compilation and threshold zero retain their policies. The
`FSLAZY03` descriptor flag binds this policy in native-cache identity while
keeping ordinary/legacy wire bytes unchanged. It also supports the existing
retained-buffer descriptor view. Program remains **176 bytes**; LazyOptions
is **88 bytes** on this host.

**Correctness: passing-set gate passes; full ES5 interpreter coverage is
incomplete.** Final tiering-off checks pass **300 library tests** (16 ignored),
**598 JS cases / 299 scripts** in default and unoptimized configurations, and
**56 integration tests** in the required targets. The linked JS corpus passes
598 cases at `inf` (**2,245,636 interpreter entries, zero compilations**) and
at `2` (**3,236 entries, 1,894 compilations**). Every case checks exact output
and empty register windows. The focused cold-compilation fixture uses a source
nonce so concurrent corpus/native replay cannot prewarm its proof of compiler
work. Separate tests cover replay, descriptor serialization and scope sharing.

The exhaustive shipping matrix includes all files in language/expressions,
language/statements, language/function-code, language/arguments-object and
built-ins/Function, plus the deterministic **8-per-group sample**. No modern
files inside those directories were filtered out: eager fallback handles
unsupported syntax.

| Policy | Variants | Passing | Passing-to-nonpassing changes |
| --- | ---: | ---: | ---: |
| Off | 41,963 | 41,906 | reference |
| 0 | 41,963 | 41,906 | 0 |
| inf | 41,963 | 41,906 | 0 |
| 2 | 41,963 | 41,906 | 0 |

All four passing sets are identical. Each has the same 45 runtime failures,
8 unsupported-compiler variants and 4 timeouts. The shipping sample subset
and the separate unoptimized sample each pass **3,955 / 3,962 variants**.
Their inherited sample nonpasses are sloppy `tco-non-eval-with.js`, both
`cache-eval-inner-function.js` variants, and both variants of comments
`S7.4_A5.js` / `S7.4_A6.js` (shipping times out; unoptimized crashes). Only
shipping runs were recorded through `test262-progress.py record` in new files.
Passing fallback variants do not extend interpreter feature coverage.

**Cold load: fails.** CPU 10, one compiler thread, one pinned CPU, fresh
private caches seeded only with that binary's prepared shared runtime, using
the same driver/protocol as the leaf checkpoint. Every digest reaches the
load-end marker: `object,object,object,undefined`. The final full-tier series
is **25.086, 24.383, 27.247 s**, median **25.086 s / 172.500 G instructions**;
same-build eager median is **15.634 s / 156.768 G instructions**. The earlier
leaf median was 26.507 s / 197.105 G. Timing is host-sensitive; the current
instruction reduction does not establish the required 2-second latency.

Coverage-changing pieces were measured separately:

| Piece | Tiered median s | Instructions G | Base functions compiled by load end | Complete-unit native code retained |
| --- | ---: | ---: | ---: | ---: |
| Whole-script scopes + control flow | 33.950 | 193.780 | 14,236 / 15,451 (92.14%) | 97.17% |
| Objects/arrays/references/methods | 17.463 | 172.722 | 8,673 / 15,451 (56.13%) | 84.67–84.71% |
| Owned arguments Scopes | 38.933 | 172.548 | 8,660 / 15,451 (56.05%) | 84.63–84.66% |
| Final correctness/full-hot policy | 25.086 | 172.500 | 8,660 / 15,451 (56.05%) | **84.64%** |

The source census is **base.js only**. Wasm code bytes cover the **combined
shim/base/harness unit**, whose top-level code is fused; they are not an exact
source-attributed base.js byte count. The intermediate ranges include an upper
bound for one late 3,143-byte Wasm batch. Final statistics count that batch
exactly: **7,450,476 initial + 614 hot = 7,451,090 native code-body bytes**,
versus **8,803,767** eager. One base function tiers up during load, leaving
**6,791 cold/interpreted functions**. There are 6,928 stubs across the complete
input, 1,501,391 header/bytecode bytes and 27,712 directory bytes. Initial unit
data is 3,317,776 bytes, plus 56 bytes for the hot batch. Bytecode/data bytes
are not compiled as Wasm instructions.

The first-fallback census includes **2,802 arrows, 1,273 lexical/destructured
binding rejections, 925 super uses, 737 constructions, 670 closure creations,
602 parameter initializers, 547 optional chains, 181 templates, 161 suspended
functions, 102 try/catch/finally bodies**, plus smaller categories. The receipt
contains every count; categories can overlap in source, and only the first
rejection is counted. The binding bucket also covers binding-budget failures.
The independent scope census finds one outlier: the outer IIFE is
**2,658,672 source bytes and 6,547 bindings**, versus the current 512-register
plan. Captured Scope storage must remove that register limit rather than
expanding the bounded register table. This function also contains modern
syntax, so completing ES5 leaves alone cannot remove its native compile
under function-wide fallback. The 2-second target needs the outer/bootstrap
path and fallback granularity addressed, alongside the remaining ES5 features.

Compilation process peak RSS is **739.5–744.3 MiB eager** and
**637.0–645.1 MiB tiered** in the final series; these include compiler/code
memory and do not establish a resident-heap reduction. The shared runtime is
1,473,376 Wasm bytes / 11,896,432 serialized native bytes, with 8,310,784 native
text bytes: **16 KiB more text than the spike reference, 8 KiB more than the
leaf checkpoint**. The tiered bootstrap has 30,748,672 native text bytes;
the one hot batch occupies another 8,192 text bytes including page alignment.
Host CLI grows from 88,824,192 to 90,446,752 bytes (+1,018,112 host text bytes).
The register table still starts empty, caps at 65,536 roots, and clears popped
windows. Temporary tail-transfer roots are cleared before invoking user code.
There is no additional unbounded retention; existing program/cache limits
remain in effect.

**Steady-state instruction gate: passes.** Exact perf-gate Zoo drivers,
linked eager versus linked threshold 2, two warmups, three fresh-process
samples per driver/policy, and separately warmed zero-iteration subtraction.
All measured windows have **zero interpreter entries and zero compilations**;
warmups compile 3–63 actual bodies. The probe uses the existing trusted native
runtime cache outside the counter window. Scores below are separate ordinary
CLI runs and remain noisy.

| Zoo | Eager instructions | Tiered instructions | Change | Eager / tiered wall score |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 1,836,996,660 | 1,838,692,220 | +0.092% | 1867 / 1852 |
| Richards | 1,279,655,502 | 1,334,953,938 | **+4.321%** | 1104 / 1036 |
| Navier-Stokes | 2,139,108,440 | 2,136,969,838 | -0.100% | 2666 / 3623 |
| DeltaBlue | 1,574,095,178 | 1,604,727,620 | +1.946% | 1182 / 1128 |
| Splay | 1,763,474,959 | 1,778,726,095 | +0.865% | 1832 / 1897 |
| Crypto | 1,214,195,137 | 1,214,843,501 | +0.053% | 1303 / 1210 |

Quick native tier-ups initially failed Richards/Navier-Stokes/DeltaBlue/Crypto
at +7.92%/+14.76%/+6.00%/+18.50%; full optimization fixes this recurring cost.
The ordinary tiering-off release perf gate passes on CPUs 10/11, score
repetitions 1, compile samples 7, with strict 5% score, 15% compile-time and
2% size budgets. All seven Wasm outputs are identical to the spike reference.
Worst score change is -2.135%; maximum compile CPU growth +2.024%; runtime
instruction changes range -0.002152% to +0.000417%. Two earlier attempts failed
only noisy scores; both remain in the receipt. No gate or budget was weakened.
`agents.py check --path .`, Python compilation and `git diff --check` pass.

This checkpoint is mergeable **opt-in**, with the ordinary gate green and the
implemented subset/matrix verified. It is **not completion of the requested
checkpoint or Phase 1**. Next: a shared captured-binding Scope layout usable
by both frontends, interpreted function/closure creation, then catch/finally
unwinding and remaining ES5 control forms, followed by the same matrix and
coverage measurements. Randomized call-tier differential mode is still absent.
The interpreter remains a CLI/program-unit experiment; the new linked-script
namespace API has not been promoted to an interpreter tier.

### Phase 1 cold-load continuation: weighted blockers

The census now attributes **each function’s own code**, including scalar/wide
entries, split helpers, async states and generator continuations, to its source
function. It does not charge an outer function for all nested bodies.
`FERROSCRIPT_TIER_CENSUS=<private prefix>` writes the oxc direct-body blocker
sets and compiler source origins beside the unit Wasm. `native_probe` with
`PROBE_CONFIG=cli PROBE_NATIVE_ROWS=<private file>` supplies exact Wasm body
and machine-code lengths; `bench/tier0/census.py` joins them. The diagnostic
mode emits byte-identical Wasm to the ordinary path (verified SHA-256). Its
extra metadata is dropped after compilation and is absent when disabled.

The following baseline is the existing 6,792-interpreted / 8,659-eager base.js
selection. Weights are inclusive: a function with several blockers contributes
to several rows. **Single-feature release** counts functions whose complete
measured blocker set contains only that feature. It is a gross code-body
opportunity, before stub overhead and changes in inlining; it is not a promise
of equivalent end-to-end savings. Selection restrictions remain prerequisites.
Machine-code weights use the release CLI configuration. Native function bodies
total 29,848,490 bytes, versus 30,748,672 bytes of executable text including
padding and trampolines; the serialized module is 49,545,824 bytes.

| Blocker | Functions affected | Wasm bytes affected | Machine bytes affected | Single-feature functions / Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| construction | 2,026 | 4,138,838 | 16,182,214 | 454 / 311,108 |
| lexical binding | 1,486 | 3,421,458 | 14,734,245 | 246 / 175,468 |
| optional chain | 1,212 | 3,072,946 | 11,748,797 | 413 / 234,244 |
| closure creation | 1,602 | 2,862,005 | 11,514,095 | 604 / 215,913 |
| for-of | 638 | 2,127,122 | 8,622,456 | 6 / 7,942 |
| template | 556 | 2,084,116 | 8,523,287 | 128 / 67,840 |
| try/catch/finally | 366 | 1,870,713 | 8,285,336 | 63 / 28,738 |
| spread | 274 | 1,546,355 | 5,952,505 | 24 / 18,037 |
| nullish coalescing | 230 | 1,479,958 | 5,373,277 | 30 / 10,699 |
| destructuring | 145 | 1,448,308 | 5,335,753 | 10 / 4,984 |
| labelled branch | 116 | 1,399,594 | 5,097,078 | 7 / 7,925 |
| suspension | 185 | 787,476 | 4,898,061 | 45 / 65,484 |
| regexp | 122 | 1,185,043 | 4,137,011 | 39 / 17,793 |
| super | 1,114 | 1,178,129 | 3,958,579 | 311 / 60,981 |
| class constructor context | 1,095 | 1,122,275 | 3,758,082 | 290 / 56,057 |
| object method/accessor | 13 | 1,025,008 | 3,450,177 | 0 / 0 |
| class | 2 | 1,008,980 | 3,392,657 | 1 / 150 |
| binding register limit | 1 | 1,008,830 | 3,392,006 | 0 / 0 |
| arrow | 2,802 | 691,851 | 2,881,013 | 2,021 / 244,280 |
| parameter initializer | 617 | 640,130 | 2,529,643 | 231 / 76,271 |
| delete | 84 | 132,726 | 592,649 | 20 / 6,448 |
| for-in | 83 | 105,080 | 504,238 | 3 / 3,472 |
| rest parameter | 66 | 31,342 | 157,996 | 4 / 795 |
| destructured parameter | 33 | 39,158 | 153,947 | 1 / 763 |
| binary operator | 13 | 12,009 | 48,145 | 5 / 1,134 |
| meta property | 6 | 2,553 | 11,842 | 0 / 0 |

There are **no direct eval or with blockers** in this base.js input. Modern
syntax inside children is charged to the children. The outer IIFE itself owns
**1,008,830 Wasm bytes across 83 native bodies** (its entry and 82 split
helpers). It is one joint dependency bundle: **6,547 bindings, 6,203 captured
bindings, 4,922 closure creations, 1,344 class definitions, 465 constructions,
72 regular expressions, seven lexical declarations, six labelled branches,
four optional chains, four object methods/accessors, three spreads, three
templates, two try statements, one destructuring, one for-of and one nullish
coalescing operation**. Removing any one blocker releases zero of this bundle.
A larger register table would not solve it. Binding storage must be separate
from bounded temporary registers, and interpreted factories must share real
Scope bindings with native descendants.

Across eager functions, **941 functions own captured bindings** (8,079 bindings total);
they own **2,080,459 Wasm bytes** including the outer IIFE. This is an overlapping
storage/closure dependency, not an additional independent savings category.
Native-created interpreted leaves already read their ancestors’ Scope storage;
they are not being rejected merely because they capture a name.

The baseline unit totals **7,450,476 Wasm code bytes**. The joined base function
rows account for almost all of them; synthetic class constructors, top-level
unit setup, shim/harness functions and remaining compiler helpers stay in
explicit separate buckets in the receipt. Class constructors’ reflection spans
cover the class; the census maps explicit constructors back to their own oxc
function rows and keeps synthetic constructors separate. Chained arrows can
share an end position and are matched by the closest start. Categories and
release opportunities must not be summed across overlapping rows.

Implementation order follows these dependencies and weights: first separate
Scope binding storage from temporary registers, as required by the outer IIFE;
then construction (the largest standalone opportunity), interpreted factories
and native-created simple arrows. The outer IIFE remains a joint modern-syntax
project, including classes and shared closure storage; ES5-only leaves cannot
release it. Every coverage increase gets a fresh cold-load series and the
actual remaining functions, code bytes and tier-up count.

The next storage step removes the **binding register limit** blocker: functions
with more than 512 function bindings use canonical-name Scope entries while
expression temporaries retain the bounded table. Parameters initialize those
entries directly from JSArgs; argument-observing functions no longer copy
parameters into the table and clear them again. Scope creation and arguments
creation have separate header flags, so a large function without arguments
observations does not allocate an arguments object. The 660-binding exact-output
regression covers both paths, missing arguments, mapped argument mutation and
healing at threshold 2. All 300 library tests and the new fixture at inf/2 pass.
This is storage groundwork: interpreted factories and stable captured layouts
across those factories are still pending, and the outer IIFE stays eager for
its remaining joint syntax bundle. It does not increase base.js coverage.

The storage step’s three cold tiered runs are **28.310, 32.487, 32.921 s**:
median **32.487 s / 172.584 G instructions**, versus eager **22.574 s /
156.825 G** in that series. Coverage remains **6,792 initial interpreted /
8,659 initial eager**, plus one 614-byte hot batch: **8,660 / 15,451 base
functions compiled by load end**, **7,451,090 complete-unit Wasm code bytes**.
The root is still eager. The previous 25.086 s baseline was recorded on a
different host-load interval; instruction work remains essentially unchanged.

Construction is the next coverage piece. Bytecode evaluates the callee and all
arguments in order, then uses the native runtime’s constructibility check,
prototype lookup, bound target handling and constructor metadata. Proxy and
derived constructors allocate their own receiver. Ordinary constructors retain
constructor-result semantics. It allocates one exact-size JSArgs vector, not
an intermediate JS array or observable Reflect arguments-list wrapper, and
clears the temporary vector root immediately after the call. Unsupported
spread and excessive argument counts retain fallback. Tests cover five-argument
calls, bound/Proxy/derived/intrinsic constructors, native new.target, primitive
and object returns, argument ordering, healing and exceptions in both
directions. The fixture passes both variants at inf (**200 interpreted entries,
zero compilations**) and at 2 (**26 entries, 26 compilations**).

Accounting for class-constructor translation context refines the first gross
construction estimate: **454** ordinary functions have construction as their
only blocker (**311,108 Wasm / 1,051,368 machine bytes**); another 57 also need
class-constructor metadata support. Class constructor bodies cannot be treated
as ordinary functions just because their body expressions are supported. The
weighted table includes that explicit context dependency. Measurements and the
complete gate reruns below determine actual release rather than assuming the
gross opportunity equals the final unit delta.

The pre-merge frozen audit at production revision `98eacaa3` (four
implementation commits, `test262/trunk` then at `917ec7f4`) is a **partial,
opt-in checkpoint**. Construction releases exactly the **454 base functions**
predicted after accounting for class-constructor context. The remaining outer
IIFE is not interpreted; factories, captured-layout publication and class
initialization are not implemented by this continuation.

| Piece | Tiered median s / G instructions | Same-series eager s / G | Base functions compiled by load end | Complete-unit Wasm code bytes by load end | Tier-ups |
| --- | ---: | ---: | ---: | ---: | ---: |
| Scope binding storage | 32.487 / 172.584 | 22.574 / 156.825 | 8,660 / 15,451 | 7,451,090 | 1 |
| Construction | 28.367 / 166.393 | 25.318 / 156.930 | 8,206 / 15,451 | 7,137,409 | 1 |
| Final parameter-width audit | **19.055 / 166.361** | **17.307 / 156.916** | **8,206 / 15,451 (53.11%)** | **7,137,409 (81.07% of eager)** | **1** |

The final tiered seconds are **19.280, 19.055, 19.050**. The instruction
reduction from the storage step is **3.61%**; host load explains much of the
wall-clock variation between series. Tiering still costs **6.02% more
instructions** than eager in the final series. The **2-second gate fails**.
All repetitions reach the same load-end digest. CPU 10, one compiler thread,
cold caches seeded only with the prepared shared runtime, and the input/engine
warmup protocol are unchanged from the earlier checkpoint.

The widened parameter field fixes a storage-boundary issue found during the
audit: temporary register indexes are u16, but formal counts in the header and
JSArgs are u32. A **65,536-parameter** emission test verifies the full count,
65,536 Scope keys and zero temporary registers; no native compilation of that
large fixture is needed. Its base.js output is byte-identical before/after the
fix (SHA-256 `63c6531f71c50d496656aa59475c9759bd1a4fc3c2ea64aa260931723bcbe9f7`).
The final validation was restarted on this representation.

The source-attribution gap in the previous checkpoint is now quantified.
These counts include implicit class constructors, and charge the one late
batch to the base function that caused it. Mixed top-level shim/base/harness
setup and compiler glue remain an explicit separate bucket.

| Source-owned base code | Eager | Previous selection | Current selection |
| --- | ---: | ---: | ---: |
| Initial Wasm code bytes | 8,764,567 | 7,419,056 | 7,107,434 |
| Initial machine function-body bytes | 34,760,339 | 29,709,529 | 28,666,422 |
| Additional late batch: Wasm / machine bytes | 0 / 0 | 614 / 3,792 | 614 / 3,792 |

Thus current source-owned base code at load end is **7,108,048 Wasm bytes
(81.10%) / 28,670,214 machine bytes (82.48%)**. The eager machine denominator
uses the benchmark's quick compiler; tiered bootstrap/native hot bodies use
full optimization. These are emitted code-body lengths, not padded ELF text
or source-span lengths. The current initial unit has **15,004 Wasm bodies**,
**7,136,795 code bytes**, **3,531,884 data bytes** and **11,628,850 total Wasm
bytes**. The census assigns **7,107,434** initial code bytes to base functions
and implicit class constructors; **29,361** remain shim/harness/setup/glue.
No nested source spans are added as independent byte weights.

There are **7,246 initial interpreted / 8,205 initial eager base functions**;
the one hot function leaves 7,245 cold. Across the complete input, **7,390
stubs** use **1,711,149 header/bytecode bytes** and **29,560 directory bytes**.
The outer IIFE remains **1,008,624 Wasm bytes across 82 bodies** in the final
census; its other blockers still form a joint dependency bundle. Construction
and the binding limit no longer block it. The remaining leading inclusive
weights are lexical bindings (1,486 functions / 3,421,143 Wasm bytes), optional
chains (1,212 / 3,072,658), closure creation (1,606 / 2,866,634), for-of
(638 / 2,126,867), templates (557 / 2,083,941) and handlers
(366 / 1,870,492). These overlap. At the current feature level, the gross
single-feature opportunities include 2,326 arrows / 355,114 Wasm bytes,
715 closure factories / 293,553, 445 optional-chain functions / 293,401,
and 296 lexical-binding functions / 235,484. Child creation/context remains a
prerequisite for factories; these are not additive promises of released code.

The storage/retention audit keeps the existing limits. Scope bindings use the
runtime's append-only entries and lazily indexed name lookup, whose geometric
growth avoids quadratic initialization. Register windows start empty, grow
within the existing 65,536-root limit and clear on return/exception; the new
construction vector root is cleared after each call. Temporaries can still
retain values until their window is overwritten or popped. No new queue,
per-operation host crossing or unbounded cache was added. Census metadata is
compile-only, proportional to source functions/blockers, and not retained by
normal artifacts. Default-off census vectors remain empty.

Final compilation peak RSS spans **708.2–742.7 MiB eager / 634.4–645.6 MiB
tiered**; this includes compiler/code memory and does not establish a runtime
heap reduction. Shared runtime size is **1,473,636 Wasm / 11,900,744 serialized
native bytes**, with **8,314,880 executable text bytes** (4,096 more text bytes
than the previous checkpoint). The bootstrap drops from **49,545,824 to
48,116,096 serialized native bytes**, and from **30,748,672 to 29,659,136 text
bytes**. The one hot batch remains 21,656 serialized bytes / 8,192 padded text
bytes; its eight actual machine bodies total 3,792 bytes. Host CLI size is
**90,512,824 bytes / 50,898,480 text bytes**. These fixed/code sizes are
separate from GC data and retained register capacity.

The final post-merge ordinary gate passes **301 library tests** (16 ignored),
**602 JS cases / 301 scripts** in default and unoptimized variants, and all
**56 integration tests** in the required targets. The full linked JS corpus
also passes 602 cases at inf (**2,844,510 interpreter entries, zero native
compilations**) and at 2 (**3,886 entries, 2,406 compilations**). Exact output
and empty register windows are checked in both corpus runs.

The final steady-state gate passes all six Zoo instruction comparisons:

| Zoo | Eager instructions | Tiered instructions | Change | Eager / tiered wall score |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 1,836,996,908 | 1,854,225,895 | +0.938% | 3047 / 3041 |
| Richards | 1,279,655,324 | 1,335,875,440 | **+4.393%** | 1889 / 1783 |
| Navier-Stokes | 2,139,108,435 | 2,136,855,670 | -0.105% | 4702 / 4299 |
| DeltaBlue | 1,574,094,964 | 1,606,822,518 | +2.079% | 1838 / 1775 |
| Splay | 1,763,475,814 | 1,787,694,325 | +1.373% | 3977 / 4889 |
| Crypto | 1,214,141,323 | 1,214,819,026 | +0.056% | 2205 / 2143 |

As before, net counts subtract setup, follow two warmups, and take medians of
three fresh processes per policy/driver. All measured windows have **zero
interpreter entries and zero compilations**. Scores are separately measured
CLI wall scores and do not replace the 5% instruction gate. The release
tiering-off perf gate also passes its strict 5% score, 15% compile-time and
2% size budgets; all seven Wasm outputs remain byte-identical to the reference.
The first off-gate attempt failed noisy RayTrace/Navier-Stokes wall scores
(-42.2% / -10.9%) while instruction checks passed. It is retained alongside
the successful repeat, without changing a budget or gate script.

The final exhaustive shipping matrix at `98eacaa3` is **41,906 passing /
41,963 variants** at each of **off, 0, inf and 2**, with **identical passing
sets, zero gains/losses**, and the same 45 runtime failures, 8 unsupported
variants and 4 timeouts. The passing set also matches the previous checkpoint's
default build. The standalone shipping and unoptimized samples each pass
**3,955 / 3,962 variants**; their inherited nonpasses are unchanged (shipping:
three runtime failures/four timeouts; unoptimized: three runtime failures/four
crashes). Shipping measurements were recorded only through
`test262-progress.py record` in five new files. The successful ordinary perf
repeat's worst score change is **-1.418%**, maximum compile CPU growth
**+11.083%**, compile instruction growth **+0.390%**, runtime instruction
range **-0.001017% to +0.001125%**, and size growth **0%**.

The combined continuation is mergeable **opt-in**, with all ordinary gates
passing. It does **not** finish the requested bootstrap/interpreter expansion
or the 2-second gate. Next checkpoint: publish a common captured Scope layout
and create interpreted functions/factories, including native-created arrows,
then class-definition/constructor context and the remaining outer-IIFE syntax
bundle. Keep counterfactual child/context dependencies explicit rather than
assuming support for one syntax label releases an entire factory. Exception
handlers, lexical loops and the linked-script interpreter API remain gaps;
randomized call-tier differential mode is still absent.

The [cold-load receipt](benchmarks/tier0-phase1-cold-load-2026-11-04.json)
contains the source-weighted census, all cold/steady samples, final passing-set
hashes, artifact sizes, successful and failed perf attempts, and validation
provenance. The incomplete first threshold-two run was deliberately stopped
when the parameter-width boundary was found; all four policies were rerun on
the final frozen binary. `agents.py check --path .`, Python compilation,
`git diff --check` and frozen-binary hash checks pass. All output, scratch,
caches and logs for this continuation are inside this worktree.

A final trunk check then found `test262/trunk` had advanced to `2b9cca96`.
Merge `b48053ad` brings in the R2 shape/property-site changes. The figures above
are preserved **pre-merge** receipts at `98eacaa3`; post-merge results follow
below. R2's 32-byte cells require tier zero to use `lookups::SITE_BYTES` both
when reserving inline cells and when advancing the dispatch PC. Its tiered
identity changes to `tier0-scope-construct-sites32-v7`. The new
`tier0_property_site_layout` case checks adjacent bytecode, own/inherited
reads, mutation and accessor transitions at both thresholds. This integration
must pass the complete gates before the merged head is handed back.

### Post-R2 integration audit

Production revision `252974b9` includes the actual trunk merge at `2b9cca96`
and the 32-byte-site fix. The focused layout regression passes both compiler
variants at inf (72 interpreter entries, zero compiles) and 2 (eight entries,
eight compiles). The ordinary suite passes **301 library tests** (16 ignored),
**618 JS cases / 309 scripts**, and **56 integration tests**. Full linked corpus
checks pass at inf (**2,847,990 entries, zero compilations**) and 2
(**4,002 entries, 2,478 compilations**), with no register windows left live.

Cold load after integration is **18.901, 18.883, 18.820 s**: median
**18.883 s / 166.323 G instructions**, against eager **17.118 s /
156.770 G**. The 2-second gate still fails. Base coverage is unchanged:
**7,246 initial interpreted / 8,205 initial eager**, plus **one tier-up**,
so **8,206 / 15,451 functions (53.11%)** compile by load end. Complete-unit
code is **7,137,127 initial + 614 hot = 7,137,741 Wasm bytes**, against
**8,804,173** eager (**81.07%**). Source-owned base code including implicit
constructors is **7,108,381 / 8,764,973 Wasm bytes (81.10%)** and
**28,670,214 / 34,760,339 machine bytes (82.48%)**. Modern syntax/factory/context
blockers are unchanged by the merge. The instruction reduction relative to
the previous continuation remains about 3.6%; timing across host-load intervals
must not be interpreted as an equivalent compiler-work reduction.

The larger cells raise header/bytecode data to **1,919,133 bytes**, with the
same **7,390 stubs / 29,560 directory bytes**. The initial unit is
**11,837,187 Wasm bytes**, including **3,739,868 data bytes** and 15,004 Wasm
bodies. Native function-body bytes remain **28,796,351** initially; padded
bootstrap text is **29,655,040 bytes**, serialized native **48,319,992**.
Shared runtime size is **1,477,478 Wasm / 11,931,176 serialized native /
8,318,976 text bytes**. This distinguishes site data growth from compiled
instruction bytes. Final peak process RSS is **743.0–747.7 MiB eager /
633.5–640.3 MiB tiered**, including compilation and code.

| Zoo, post-merge | Eager instructions | Tiered instructions | Change | Eager / tiered wall score |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 1,528,636,794 | 1,544,857,424 | +1.061% | 3538 / 3454 |
| Richards | 1,249,255,313 | 1,304,345,447 | **+4.410%** | 1890 / 1742 |
| Navier-Stokes | 2,139,358,908 | 2,136,565,333 | -0.131% | 4642 / 4624 |
| DeltaBlue | 1,442,914,495 | 1,475,245,125 | +2.241% | 1971 / 1867 |
| Splay | 1,689,161,031 | 1,707,581,630 | +1.091% | 4615 / 4501 |
| Crypto | 1,211,704,190 | 1,212,115,089 | +0.034% | 2270 / 2265 |

The post-merge steady-state instruction gate passes, with zero interpreter
entries/compilations in measured windows. The ordinary release perf gate also
passes against the original `b94a2d57` reference, with the same strict budgets:
worst wall score **-3.136%**, maximum compile CPU **+1.870%**, compile
instructions **+0.314%**, runtime instructions **-17.922% to +0.318%**, and
Wasm size **+0.389%**. R2 changes default runtime output, so the pre-merge
byte-identity statement no longer applies to this merged comparison. No gate,
runner, adapter or budget was changed.

The post-merge exhaustive matrix is complete: **41,906 / 41,963 passing** at
**off, 0, inf and 2**, with **identical passing sets and zero gains/losses**.
The default passing set also matches the pre-merge build. Every policy retains
the same 45 runtime failures, eight unsupported variants and four timeouts.
Standalone shipping/unoptimized samples each pass **3,955 / 3,962** with the
same inherited nonpasses. Five further shipping measurements were recorded
through the required script. Both binary hashes remained frozen throughout.

The [post-R2 receipt](benchmarks/tier0-phase1-post-r2-2026-11-04.json) supersedes
the pre-merge gate/footprint numbers for the merged head. It includes raw cold
and steady samples, the source-attributed census, strict release perf results,
passing-set hashes, artifacts and the post-merge validation provenance.
`agents.py check --path .`, Python compilation and `git diff --check` pass.
The combined checkpoint is mergeable **opt-in**, with the ordinary gate green;
it is **not completion of the cold-load gate or interpreter expansion**. The
next implementation remains shared captured layouts and interpreted factories,
arrows and class initialization, followed by the remaining outer-IIFE bundle.

## Phase 2: interpreted factories and arrows

This checkpoint begins the requested closure/lexical-binding step. Ordinary
function expressions, top-level function declarations and arrows can now be
created inside an interpreted function. Both concise and block arrow bodies
can run as bytecode. Arrows retain lexical `this` and `arguments`; ordinary
functions retain their own arguments objects. The selector continues through
an interpreted parent and independently chooses bytecode or native code for
its children. A child with a handler or other unsupported syntax therefore
keeps its native body without forcing its factory native.

Creation uses a small native island per source site. It borrows the current
interpreter frame and calls the existing native creation sequence directly,
without a wrapper Function, another argument vector or a JavaScript call-budget
entry. Named-expression scopes, function names, source descriptors, strictness,
nonconstructibility and arrow binding keep their existing implementation.
These helpers keep the generic frame ABI: scalar adapters that obtain their
code from `current_function` would invoke the enclosing function instead.
Optimized units patch their bytecode operands with code-table indices after
linking. Unoptimized units share one immutable funcref holder and one table
root per site. Those roots have the same Store lifetime as the compiled code.

A factory owns Scope storage for its parameters and vars. Native children and
subsequent tier-ups receive exact slot/depth metadata, including a named
expression's private self-binding. Each factory's immutable layout is shared
across its creation sites; a large factory does not copy its entire layout per
child. Hot native parents create fresh native children using their native
layout, while old closures retain their original shared Scope. Only expression
temporaries occupy the bounded register table. Scope layouts and bytecode
remain owned by the compilation/program; no AST mirror survives emission.

`let`/`const`, TDZ, destructuring and block function declarations still use the
native fallback in this checkpoint. The outer IIFE consequently remains
native. Suspension and creation of suspending functions remain native too.
The next coverage work is lexical binding initialization and TDZ, followed by
class/constructor islands using the shared storage bridge. The implementation
and coverage changes are opt-in; the positive-tier cache identity is v10.


**Source-site fallback and Scope lifetime.** The first threshold-2 matrix
found that a factory's initially native child and the child emitted with its
hot native body had separate tagged-template caches. Until template sites have
stable identity across tiers, factories containing such sites stay native.
The guard indexes sites during the existing whole-script AST walk. Its
regression passes at threshold 2; the earlier failed attempt is retained in the
measurement provenance.

Captured Scope storage initially also retained uncaptured locals after return.
The emitter now marks unobserved binding values for clearing when the frame
returns or unwinds. Captured values stay in their fixed slots. Observed
arguments preserve parameter cells for mapped aliases; the implicit arguments
binding is retained when a nested arrow observes it. No additional initializer
table is needed: a private high bit in each Scope-key entry marks cleanup, and
initialization strips it before declaring the binding.

The matched sixteen-factory heap probe grew from **325,840 to 1,374,288 live
bytes** when temporary buffers grew from 1 byte to 64 KiB before the fix. After
the fix both sizes retain **322,896 bytes** at infinity. The final expanded
regression covers return, throw, mapped aliases and arrow arguments: both
sizes retain **326,240 bytes** at infinity and **325,728 bytes** at threshold 2.
These are post-collection guest-heap measurements, separate from compilation
RSS and code. Scope binding metadata and slot capacity remain allocated while
a closure retains its Scope; a later compact captured-only layout can reduce
that cost. Cleanup prevents those slots from retaining otherwise dead object
graphs.

**Cold-load gate: not met.** On one pinned CPU with one compiler thread and
only the shared runtime cached, the final three-run median is **17.469 s /
154,119,226,774 instructions**, versus **17.552 s / 156,776,188,707** for the
preserved eager build. The previous checkpoint's tiered median was 18.883 s /
166,322,688,240 instructions. The first factory/arrow implementation measured
16.699 s / 153,931,336,354 before the template-site guard and lifetime cleanup;
wall time varies across these series. All loads reach the same check output,
`object,object,object,undefined`.

The final load leaves **5,723 / 15,451 explicit base.js functions native
(37.04%)**, including one tier-up; initially 9,729 run as bytecode and 5,722
stay native. The previous checkpoint compiled 8,206 functions during load.
The combined dom-shim/base unit compiles **6,601,574 initial Wasm code bytes**
and one **615-byte** hot body, versus **8,804,173** eager code bytes. Its
**1,036 native creation helpers cost 33,606 Wasm / 157,191 machine-code bytes**,
already included in those totals. The bytecode/header payload is 2,497,340
bytes, its directory 39,520 bytes, and total initial unit Wasm 11,805,111 bytes.
Bytecode/data growth therefore offsets much of the native-code reduction in
the downloaded Wasm size; reducing native compilation is the objective here.

Source-attributed base code, including 250 implicit constructors and creation
helpers, totals **6,562,046 Wasm / 26,555,095 machine-code bytes** through load,
versus **8,764,973 / 34,760,339** eager: **74.87% / 76.39%** remains. The whole
unit's initial machine bodies occupy 26,686,612 bytes, before the one hot batch.
The outer IIFE still owns 1,004,000 Wasm bytes across 82 native bodies and has
6,547 bindings, 6,203 captured. Supporting its bindings alone cannot release
it: its direct body also contains classes, methods, optional chaining,
iteration, regexp literals, templates, handlers and suspending-function
creation. Native creation of async/generator children can be outlined later
without requiring interpreter suspension at the same time.

Remaining source-weighted blockers are below. Inclusive weights overlap;
the last column releases functions having that blocker alone. They are gross
current native body bytes, before any new island/interpreter overhead.

| Blocker | Functions | Inclusive Wasm bytes | Inclusive machine bytes | Alone functions / Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| Lexical bindings | 1,486 | 3,415,221 | 14,745,041 | 386 / 320,164 |
| Optional chaining | 1,212 | 3,066,828 | 11,752,681 | 591 / 388,939 |
| for-of | 638 | 2,121,897 | 8,630,232 | 10 / 14,417 |
| Templates | 557 | 2,078,901 | 8,533,803 | 232 / 135,078 |
| try/catch/finally | 366 | 1,865,417 | 8,295,768 | 95 / 55,122 |
| Spread | 274 | 1,541,421 | 5,960,963 | 101 / 79,133 |
| Nullish coalescing | 230 | 1,474,849 | 5,380,935 | 56 / 27,054 |
| Destructuring | 145 | 1,442,859 | 5,342,845 | 21 / 14,066 |

The mergeable scope is the ordinary closure/arrow and shared-storage portion
of the first requested step. Lexical TDZ/destructuring remains the next
checkpoint, followed by class/constructor context and the outer IIFE's joint
syntax dependencies. A random-call tiering differential mode is still absent.

**Correctness gate: passes.** Each shipping run selects 22,000 files /
**41,963 variants** from the expanded selection (the full expressions and
statements directories already include arrow tests), at off, 0, infinity and
2. Each finishes with **41,906 passes, 45 runtime failures, 8 unsupported
variants and 4 timeouts**. Passing sets are identical across all four policies
and to the previous default build. No runner, adapter or gate was changed.
The shipping and unoptimized samples each pass **3,955 / 3,962 variants**;
the seven inherited non-passes are three runtime failures and four timeouts
(shipping) or crashes (unoptimized). Sample batches use size 1 to avoid
repeated batch bisection around the existing nonterminating comment tests;
the timeout remains 90 seconds.

The JS corpus passes **628 cases / 314 scripts** in default and unoptimized
configurations at both infinity and 2. Infinity executes **4,672,730 interpreter
entries with zero compilations**; threshold 2 executes **4,656 entries and
2,706 compilations**. Register windows are empty afterward. The default-off
merge gate also passes: **303 library tests, 16 ignored, 628 JS cases and 56
integration tests** across the requested targets.

**Steady-state instruction gate: passes.** Exact Zoo perf-gate drivers,
threshold 2 versus eager, two warmups and three fresh-process samples, with
zero-iteration setup subtracted. Every measured window reports **zero
interpreter entries and zero compilations**. Wall scores are reported
separately; they do not replace the requested instruction gate.

| Zoo | Eager instructions | Tiered instructions | Change | Eager / tiered wall score |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 1,528,636,794 | 1,528,716,947 | +0.005% | 3538 / 3461 |
| Richards | 1,249,255,307 | 1,304,314,877 | +4.407% | 1866 / 1772 |
| Navier-Stokes | 2,139,358,878 | 2,136,557,889 | -0.131% | 5001 / 4986 |
| DeltaBlue | 1,442,914,495 | 1,477,982,066 | +2.430% | 1949 / 1849 |
| Splay | 1,689,161,138 | 1,707,573,031 | +1.090% | 4695 / 4644 |
| Crypto | 1,211,745,637 | 1,212,153,090 | +0.034% | 2229 / 2224 |

**Default-off release perf gate: passes.** The reference is the preserved
`4a4ed001` release (production code `252974b9`), and the candidate is
`c5858252`, in separate in-worktree target directories, CPUs 10/11, one score
repetition and seven compile repetitions. Both score budgets are explicitly
5%, compile CPU 15%, and size 2%. Worst score change is **-0.731%**, worst
compile CPU change **+0.986%**, compile instructions fall **0.215–0.277%**,
and runtime instructions range **-0.00471% to +0.0000852%**. All seven Wasm
sizes are unchanged. Final cold-process peak RSS is **604.2–611.3 MiB tiered**
versus **734.1–752.4 MiB eager**; these combine compilation and runtime memory
and are not a steady guest-heap measurement.

The fixed shared runtime occupies **1,477,866 Wasm bytes / 11,931,424
serialized native bytes / 8,318,976 native text bytes**: 388 more Wasm bytes and
248 more serialized bytes than the previous checkpoint, with unchanged text
pages. The register table still starts empty, caps at 65,536 roots and clears
popped windows. Native helpers add no per-call wrapper Function or argument
buffer; unoptimized builds retain one compact code holder per creation site.

`test262/trunk` (`2b9cca96`) was merged/checked during the session and again
before recording; it was already an ancestor. `scripts/agents.py check --path
.` and diff checks pass. The [Phase 2 measurement receipt](benchmarks/tier0-phase2-factories-2026-11-05.json)
contains all cold samples, exact source census, native footprints, steady
windows, wall scores, default-off perf comparisons and correctness counts.
Five shipping reports were recorded with `scripts/test262-progress.py record`;
the unoptimized sample is retained in the receipt, since that command accepts
shipping measurements only. Protected aggregate progress files are unchanged.

## Phase 2: lexical storage, TDZ and destructured declarations

This checkpoint completes the next binding step. Interpreted functions now
predeclare `let` and `const`, initialize their existing cells, enforce TDZ and
immutable writes, and create separate block, switch and classic-for lexical
environments. Function-body lexicals share the function environment with
simple parameters and vars; no extra scope or lookup hop is needed there.
Captured classic-for `let` bindings get fresh cells before the first iteration
and before each update. Uncaptured headers reuse their cells. Break and
continue unwind the appropriate block scopes; return and exceptions unwind
all live lexical scopes before releasing the register window.

Native children and later native tier-ups receive the exact lexical slot and
depth metadata of their interpreted creator. Creation sites share immutable
layout maps rather than copying a large parent's binding map. Cells outside
the expression working set live in Scope storage; the bounded table still
holds only temporaries and one current-scope root. Binding count consequently
does not consume the 512-register budget. The outer IIFE's remaining syntax,
not that binding budget, still prevents interpreting it.

Destructured **declarations** use native islands for the complete declaration
list. This preserves iterator closing, computed keys, defaults, rest, order
and TDZ through the existing lowering. The island borrows `this`, arguments,
the current lexical environment and the function var environment. Initializers
read the lexical environment; `var` writes target the function environment.
There is no Function wrapper, argument-vector copy, host call or extra
JavaScript call-budget entry. Destructured assignments and parameters remain
native. Declaration lists containing nested function/class creation, `super`,
`new.target` or suspension retain the enclosing-function fallback until those
contexts can be preserved by islands too. Block function declarations and
special lexical names `arguments`/`eval` also remain native.

The bytecode ABI/cache identity is v11. Root initialization entries now carry
both the key/cleanup bit and declaration flags (eight bytes rather than four).
Lexical layout records are immutable; a block allocates a Scope and binding
storage only on entry. Per-iteration copying occurs only for captured headers
and copies the exact entry count; lookup indexes are recreated on demand.
One extra register-table root tracks the current scope across calls and
exception unwinding. Cleanup clears uncaptured values in abandoned lexical
scopes as well as in the function scope; captured slots and argument aliases
remain live. The expanded return/throw lifetime probe retains **328,800 bytes
for both buffer sizes at infinity**, and **325,888 bytes for both at threshold
2**, for 1-byte versus 64-KiB temporary buffers. Scope metadata and capacity
remain retained through an escaped closure; these figures are guest heap
after collection, separate from compiler and native-code memory.

The first full threshold-2 corpus exposed two pre-existing native disagreements
with the new interpreter path. A conditional object-pattern default could hide
a `var` declaration from hoisting in an unoptimized lexical block. Native
lowering now materializes only control-flow-bearing var-pattern values before
the declaration's argument sequence, then clears that temporary immediately.
A hoisted var sharing a parameter's name could also make binding analysis
localize a cell observed by mapped arguments: its first declaration carried
var flags. Analysis now computes the mapped parameter IDs once per affected
function and preserves their cells regardless of those first flags. The new
regression compares exact outputs before and after tier-up, including native
threshold zero, in both optimization configurations. These native fixes also
apply with tiering off; the full gates are rerun against them.

**Cold-load gate: not met.** The final three-run median, on CPU 10 with one
compiler thread and only the shared runtime cached, is **18.888 s /
147,406,640,576 instructions**, versus matched eager **19.527 s /
157,110,340,679 instructions**. This is 6.176% fewer instructions than matched
eager and 4.355% fewer than the previous tiered checkpoint's 154.119G. Wall
times vary across sessions; the 2-second target remains far away. The initial
coverage piece before the native fixes measured **18.245 s /
147,393,698,989 instructions**, versus 18.955 s / 156,660,855,510 eager. That
attempt failed correctness and is retained as intermediate provenance, not as
a passing checkpoint. Both series reach `object,object,object,undefined`.

The final load compiles **5,352 / 15,451 explicit base.js functions (34.64%)**,
including **one tier-up**. Initially **10,100 run as bytecode and 5,351 stay
native**, releasing 371 more functions than the factory checkpoint. The one
hot source remains the same 46-byte function. Source-attributed base code,
including 250 implicit constructors and native islands, totals **6,231,978
Wasm / 25,288,486 machine-code bytes** through load. This leaves **71.10% /
72.75%** of the preserved eager build's 8,764,973 / 34,760,339 bytes.

The combined dom-shim/base unit initially compiles **6,272,069 Wasm code
bytes / 25,414,304 machine-body bytes**; the hot batch adds **615 / 3,792
bytes**. Its **1,184 creation islands cost 38,409 Wasm / 179,846 machine
bytes**, and **26 declaration islands cost 5,541 / 22,030 bytes**, included
in the totals. Header/bytecode/initialization/layout storage occupies 2,929,745
bytes, plus a 41,004-byte directory. Initial unit data is 4,777,652 bytes;
total Wasm is 11,895,735 bytes, so bytecode/data growth again offsets the
reduced code size in the portable artifact. Initial native text is 26,169,344
bytes and serialized native output 44,206,216 bytes, separate from live data.

The outer IIFE still owns **1,002,150 Wasm / 3,387,710 machine bytes across
82 native bodies**, with **6,547 bindings / 6,203 captured**. Its remaining
direct blockers jointly include classes, methods/accessors, optional chains,
for-of, nullish coalescing, templates, handlers, labelled branches, spread,
regexp and creation of suspending functions. Lexical binding/destructured
declaration initialization is no longer among its blockers. Interpreting its
storage therefore also needs safe islands or coverage for those constructs;
raising the register limit would not release it.

Remaining source-weighted blockers are below. Inclusive weights overlap;
the last column is the gross current Wasm footprint released when that
blocker is the only remaining one. These estimates precede new interpreter
or island overhead. Supported declaration-island contents are excluded from
blocker scans; their machine code remains charged to their owning source row.

| Blocker | Functions | Inclusive Wasm bytes | Inclusive machine bytes | Alone functions / Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| optional chain | 1,212 | 3,064,807 | 11,735,833 | 663 / 522,686 |
| for-of | 638 | 2,120,074 | 8,617,398 | 322 / 259,990 |
| template | 557 | 2,076,714 | 8,519,670 | 260 / 166,626 |
| try/catch/finally | 366 | 1,863,011 | 8,272,395 | 167 / 118,383 |
| spread | 274 | 1,539,465 | 5,948,418 | 111 / 94,102 |
| nullish coalescing | 230 | 1,472,877 | 5,368,129 | 64 / 36,403 |
| labelled branch | 116 | 1,392,819 | 5,093,154 | 19 / 38,870 |
| suspension | 185 | 787,197 | 4,901,312 | 91 / 160,632 |
| regexp | 122 | 1,178,277 | 4,131,212 | 65 / 39,936 |
| super | 1,114 | 1,175,978 | 3,955,294 | 368 / 135,392 |
| class constructor context | 1,095 | 1,119,781 | 3,753,426 | 386 / 116,107 |
| parameter initializer | 617 | 639,552 | 2,529,008 | 330 / 149,334 |

Pattern-context fallback remains in six functions (176,506 inclusive machine
bytes); destructured assignments in 19 (183,212), destructured parameters in
33 (153,830), and rest parameters in 66 (157,730). No base functions are held
by eval/with or the tagged-template-site guard. These categories overlap too.

Cold-process peak RSS is **574.3–591.2 MiB tiered**, versus **713.4–741.0 MiB
eager**. This includes compilation and execution and is not a steady guest-heap
measurement. The fixed shared runtime grows to **1,478,847 Wasm bytes /
11,936,472 serialized native bytes / 8,323,072 native text bytes**: increases
of 981 / 5,048 / 4,096 bytes from the preceding checkpoint. The register table
still starts empty, caps at 65,536 roots, and clears popped windows.

**Steady-state instruction gate: passes.** Threshold 2 versus eager, two
warmups and three fresh-process samples, with zero-iteration setup subtracted.
All measured windows report zero interpreter entries and zero compilations.
Wall scores are shown alongside the instruction metric.

| Zoo | Eager instructions | Tiered instructions | Change | Eager / tiered wall score |
| --- | ---: | ---: | ---: | ---: |
| raytrace | 1,528,636,943 | 1,528,722,723 | +0.006% | 2467 / 2331 |
| richards | 1,249,255,111 | 1,304,315,067 | +4.407% | 1392 / 1277 |
| navier-stokes | 2,139,358,946 | 2,136,557,872 | -0.131% | 4669 / 4568 |
| deltablue | 1,442,914,487 | 1,477,982,130 | +2.430% | 1808 / 1547 |
| splay | 1,689,160,996 | 1,707,573,031 | +1.090% | 4376 / 3851 |
| crypto | 1,211,735,888 | 1,212,077,875 | +0.028% | 2136 / 2145 |

**Correctness gate: passes.** The expanded matrix selects **22,013 files /
41,989 variants**, adding the complete destructuring and rest-parameter
directories to the preceding full expressions/statements selection (which
already includes arrows, let/const, classic-for and switch). Shipping off,
0, infinity and 2 each finish with **41,932 passes, 45 runtime failures,
8 unsupported variants and 4 timeouts**, with exactly identical passing sets.
All 41,963 shared variants have the previous default's passing set, and all
26 added variants pass. The shipping and unoptimized samples each pass
**3,955 / 3,962 variants**, retaining the same three runtime failures and four
timeouts (shipping) or crashes (unoptimized). Sample batches remain size 1,
jobs 8, timeout 90 seconds; no runner, adapter or gate was changed.

The full JS corpus passes **632 cases / 316 scripts** in both optimization
configurations at infinity and 2. Infinity executes **4,673,202 interpreter
entries / zero compilations**; threshold 2 executes **4,822 entries / 2,768
compilations**. Register windows are empty afterward. The default-off merge
gate passes **303 library tests, 16 ignored, 632 JS cases and 56 integration
tests**, across every requested target. The boundary proof now checks exact
lexical/pattern outputs at zero, infinity and 2 as well as actual interpreter
entries and compilation counts.

This is a mergeable opt-in lexical/TDZ/declaration checkpoint, with the two
shared native correctness fixes. It is
not completion of the outer-IIFE step or the 2-second gate. The next checkpoint
is the outer IIFE's shared storage with sound finer fallback for its joint
constructs; optional chaining/nullish coalescing, for-of/iterators and templates
follow in measured weight order, then class/constructor context. Creation of
suspending children can use native islands before interpreter suspension is
implemented. Tagged-template source identity, block functions, parameter
patterns/defaults/rest and a random-call tiering differential mode remain gaps.

**Default-off release perf gate: passes on the final repeated check.** The
reference is the preserved `41f1317c` release (production `c5858252`), and the
candidate production revision is `0f4a2d2e`, in separate in-worktree target
directories. CPUs are 10/11, compile repetitions seven, and final score
repetitions three. Both score budgets remain 5%, compile CPU 15%, size 2%,
and instruction budget 3%. Worst score change is **-0.804%**, worst compile
CPU change **+0.845%**, compile instructions grow **0.376–0.449%**, and runtime
instructions range **-0.00582% to +0.000594%**. All seven Wasm outputs are
byte-identical to the reference.

The two preceding single-score checks failed wall scores: first RayTrace
-10.841%, Navier-Stokes -5.161%, DeltaBlue -7.588%; after other tests finished,
RayTrace alone still measured -14.367%. These were not treated as passes.
Three interleaved same-artifact pairs per individual core did not reproduce
the RayTrace drop: reference/candidate medians were **4237 / 4283 on CPU 10**
and **4279 / 4283 on CPU 11**. The final full gate therefore uses three
rotating score repetitions, with unchanged strict budgets, and passes. Both
failed attempts, all paired controls and the final result remain in the
receipt; instruction counts and byte identity support the timing-noise
interpretation but do not replace the recorded score checks.

`test262/trunk` (`2b9cca96`) was merged/checked during the session and before
reporting; it was already an ancestor. `scripts/agents.py check --path .`
and diff checks pass. All build output, caches, logs and measurement scratch
are inside this worktree. Five shipping reports were recorded with
`scripts/test262-progress.py record`; protected aggregate progress files are
unchanged. The [lexical checkpoint receipt](benchmarks/tier0-phase2-lexical-2026-11-05.json)
contains raw cold samples, source-weighted code counts, native footprints,
heap measurements, both samples, exact passing-set comparisons and every
perf attempt.

## Phase 2: optional chains, nullish expressions, templates and labels

The `agent/tier0-syntax-a` lane starts at `44e1c31d`; implementation is
`ec42f517`, with the explicit matrix manifest in `2ddfd2cd`. It interprets
optional named/computed reads and calls, short-circuits the entire current
chain before skipped keys/arguments, and preserves method receivers across
parentheses. Grouping ends a chain's short-circuit region. `??` and `??=` use
nullish branches; assignment resolves and reads a reference once before RHS
effects. There are no `??=` occurrences in this base.js, but it is covered.
Untagged templates preserve cooked UTF-16 and perform ToString with the string
hint before the next substitution. Tagged templates keep the native identity
fallback. Labelled loops reuse their existing test/update and lexical-unwind
paths; labelled non-loop breaks have distinct targets. Optional returned calls
reuse the interpreter's existing self-tail-call path.

These paths add no host crossing, argument wrapper, label map, guest cache or
queue. Labels and guard fixups die with emission. Template concatenation uses
one reusable temporary and existing string/conversion helpers. The bytecode
cache policy is v12. Headers/bytecode/initializers/layouts grow from 2,929,745
to **4,014,799 bytes**, plus a **45,136-byte directory**. Initial unit data is
5,872,568 bytes and total portable Wasm 12,031,794 bytes: native compilation
savings remain the objective, and data growth offsets code savings in the
portable artifact. The shared runtime adds **117 Wasm bytes**, reaching
**1,478,964 Wasm / 11,936,472 serialized native / 8,323,072 native text bytes**;
serialized size and text pages are unchanged. Register windows still start
empty, cap at 65,536 roots and clear on pop. Existing temporary roots can live
until overwritten or popped; strings and their conversions still allocate.
Scope storage and finer fallback granularity belong to the parallel lane.

**Cold-load gate: not met.** On CPU 10, one compiler thread, quick program
units and only the shared runtime initially cached, the three-run median is
**18.202 s / 130,423,086,649 instructions**, versus matched eager **16.662 s /
156,940,831,948 instructions**. Instructions fall **16.90%**, and **11.52%**
from the lexical checkpoint's 147.407G. Wall times remain variable on the shared
host; this is not a wall-speed win or completion of the 2-second target. The
repeat reserves CPUs 10/11 from this worktree's current Test262 workers after
its other test jobs finish; external load remains uncontrolled. The earlier
busier series is retained separately (17.528 s / 130.425G tiered; 32.257 s /
156.981G eager). All loads reach `object,object,object,undefined`.

The final load compiles **4,319 / 15,451 explicit base.js functions (27.95%)**,
including **one tier-up**: initially **11,133 interpreted / 4,318 native**,
releasing **1,033** more functions than the lexical checkpoint. With the actual
quick-unit settings, base-attributed native bodies, including 250 implicit
constructors and native islands, total **22,732,470 bytes through load**; the
combined shim/base unit totals **22,886,593 bytes**. These include the hot
batch's **4,275 native bytes / 602 Wasm code bytes**. For comparison with the
previous census's speed-optimized native compilation, the matched source
census is **5,324,934 Wasm / 22,271,288 native body bytes through load**,
**60.75% / 64.07%** of the preserved eager base footprint. The two native
configurations are recorded separately; the prior census's optimized machine
bytes must not be described as the quick compiler's exact output.

The initial combined unit emits **5,366,476 Wasm code bytes**. Its quick
native artifact has **23,601,152 text bytes / 41,337,016 serialized bytes**,
separate from the cached runtime and live guest data. Its **1,403 creation
islands / 38 declaration islands** are included in the census.
Cold process peak RSS is **537.7–562.2 MiB tiered**, versus **733.5–750.6 MiB
eager**. These peaks combine compilation, execution and native mappings;
they do not measure steady guest heap or prove that lower allocation traffic
alone reduced resident memory.

The remaining source-weighted blockers below use the same speed-optimized
native configuration as the preceding census. Inclusive weights overlap;
alone Wasm bytes are gross opportunities before new bytecode/island overhead.

| Blocker | Functions | Inclusive Wasm bytes | Inclusive native bytes | Alone functions / Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| for-of | 638 | 2,116,201 | 8,600,217 | 460 / 544,024 |
| try/catch/finally | 366 | 1,859,290 | 8,247,934 | 220 / 204,355 |
| spread | 274 | 1,535,622 | 5,929,103 | 143 / 176,745 |
| suspension | 185 | 787,289 | 4,898,117 | 111 / 286,979 |
| regexp | 122 | 1,174,548 | 4,112,498 | 87 / 75,354 |
| super | 1,114 | 1,175,071 | 3,953,870 | 431 / 218,043 |
| class constructor context | 1,095 | 1,119,047 | 3,754,741 | 402 / 155,459 |
| parameter initializer | 617 | 639,462 | 2,528,223 | 408 / 249,070 |

Optional chains, coalescing, untagged templates and labels are gone from this
blocker set. The three remaining template-bearing native bodies use tagged
templates (two alone, 1,683 Wasm bytes). The outer IIFE still owns **998,284
Wasm / 3,368,445 optimized native bytes across 82 native bodies**, with
**6,547 bindings / 6,203 captured**. Its joint blockers are class/method context,
for-of, regexp, spread, handlers, tagged templates and suspending-child creation.
The parallel outer lane owns storage and finer native fallback; no changes to
those mechanisms are included here.

**Steady-state instruction gate: passes.** Threshold 2 versus eager, two
warmups and three fresh-process samples, with zero-iteration setup subtracted.
Every measured window has zero interpreter entries and zero compilations.

| Zoo | Eager instructions | Tiered instructions | Change |
| --- | ---: | ---: | ---: |
| RayTrace | 1,528,636,798 | 1,528,716,946 | +0.005% |
| Richards | 1,249,255,317 | 1,304,314,885 | +4.407% |
| Navier-Stokes | 2,139,358,945 | 2,136,557,992 | -0.131% |
| DeltaBlue | 1,442,914,498 | 1,477,981,926 | +2.430% |
| Splay | 1,689,160,993 | 1,707,567,811 | +1.090% |
| Crypto | 1,211,705,456 | 1,212,121,855 | +0.034% |

**Default-off gate: passes.** There are **303 passing library tests, 16
ignored, 634 JS cases / 317 scripts** in both compiler configurations and
**56 passing integration tests** across the requested targets. The linked
corpus also passes all 634 cases at infinity (**4,676,000 interpreter entries,
zero compilations**) and 2 (**4,888 entries / 2,828 compilations**), with empty
register windows afterward. The boundary test compares exact syntax outputs
at 0, infinity and 2 and proves actual entries and native compilation. The
ordinary minimal and six Zoo Wasm files are byte-identical to the saved
pre-change reference; the release perf gate is skipped under the user's
explicit byte-identity rule.

**Correctness gate: passes.** The explicit expanded matrix is the union of
the complete expressions, statements, function-code, arguments-object,
Function, destructuring and rest-parameter directories and the deterministic
8-per-group sample. The manifest also explicitly lists optional-chaining,
coalesce, logical-assignment, template-literal and labeled; they are already
contained in the parent directories, so this remains **22,013 files / 41,989
variants**. Shipping off, 0, infinity and 2 each report **41,932 passes,
45 runtime failures, 8 unsupported variants and 4 timeouts**, with exactly
identical passing sets. The separate shipping and unoptimized samples each
pass **3,955 / 3,962 variants**, with identical passing sets; the same three
runtime failures and four shipping timeouts/unoptimized crashes remain.
The complete shipping matrix also reruns the development selection with
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`. No runner, adapter, gate or protected
aggregate ledger was changed.

`agent/tier0-phase1` (`44e1c31d`) was merged before the checkpoint gate and
checked again before handoff; it was already an ancestor both times. This
lane follows the user's integration-branch instruction instead of merging
`test262/trunk`. `scripts/agents.py check --path .` and diff checks pass.
Five shipping measurements were recorded with `scripts/test262-progress.py
record`; final-gate output, private caches, binaries and scratch remain inside
this worktree.
The [syntax checkpoint receipt](benchmarks/tier0-syntax-a-2026-11-05.json)
contains passing-set hashes, all cold samples, both exact native configurations,
source-weighted blockers, native and bytecode footprints, corpus counts and
Zoo windows. The [lane note](tier0-syntax-a.md) records implementation details,
intermediate checks and the labelled-iterator integration boundary.

This completes the requested syntax lane as an opt-in checkpoint. The cold
2-second gate remains red. Next work is the parallel outer-IIFE storage/finer
fallback integration and the weighted remaining for-of, handler, spread,
regexp and class/context paths. Interpreter suspension, eval/with and random
call-by-call tiering schedules remain gaps.

## Phase 2: outer storage and native islands (outer lane)

This lane starts at `44e1c31d`. The prior lexical checkpoint already removed
binding count from the 512-temporary-register budget. A new executable fixture
uses **6,547 captured bindings**, matching the outer IIFE, and preserves escaped
cells across parent tier-up. The frontend proof checks 6,548 Scope slots including
its parameter and fewer than 16 temporary registers. The implementation keeps
the bounded register table and shares immutable layouts across native children.

Before syntax-b integration, native islands cover class definitions, object methods/accessors, spread,
regexp literals, creation of suspending children, and self-contained try,
for-of and for-in statements. Anonymous class naming contexts are outlined as
complete declarations, assignments or object literals so native lowering sets
the name before static initialization and preserves static `name` overrides.
Class static blocks keep their own var scope. Helpers get independent native
control-flow/suspension metadata and borrow the interpreter's Scope, receiver
and original arguments without a Function wrapper or another JS call entry.

A var initializer in an island must assign even `undefined`; a var declaration
without an initializer must preserve the existing cell. A small **unit-local**
binding helper now distinguishes those operations and also fixes that distinction
for declaration-pattern islands. The shared runtime is unchanged. Strict returned spread calls, returns,
branches leaving a statement island, catch/var shadowing, constructor metadata,
with, for-await and block function declarations retain whole-function fallback.
Tagged-template identity keeps its prior conservative guard. This initial positive-tier cache
identity is v15; tiering off and zero retain the existing compiler path.

The cost audit keeps Scope layouts shared, indexes creation-site lookup rather
than rescanning a large parent's creations, and leaves regexp-only leaf bindings
in registers. Native helpers and metadata remain unit/Store-owned; no new
per-call bridge object, argument copy, host transition or unbounded cache is
introduced. Native constructs still have their ordinary semantic allocations.
See [the lane note](tier0-native-islands.md) for the fallback boundaries.

The measurement-only integrated checkpoint below supersedes these initial
island boundaries. The user deferred the remaining correctness runs.

The integration audit additionally models delayed instance-field references as
captures, including block and per-iteration cells. Class declarations' private
self-name references are separated from their mutable outer name despite sharing
an oxc symbol. The initial class-lifetime probe retained **340,384 versus
1,388,832 guest-heap bytes** for 1-byte versus 64-KiB buffers at infinity,
revealing that unused outer class bindings kept their private static data alive.
The correction and final repeated measurements are included in this checkpoint.

### Outer + syntax-b measurement checkpoint (2026-11-05 UTC)

The user stopped the pending suites and explicitly deferred correctness runs to
measure the merged implementation. Merge `67d3b319` incorporates syntax-b
`086952d8`; `23b5c211` restores the safe for-in island dispatch omitted during
conflict resolution. `agent/tier0-phase1` (`28abd984`) is already an ancestor.
No Test262, JS corpus, library or integration suite was run for this measurement
checkpoint. Earlier interrupted matrices are not a merged correctness gate.

Syntax-b now emits iteration, handlers, spread and patterns directly as bytecode.
Both creation collectors walk interpreted patterns and parameter defaults.
The merge preserves cleanup/iterator closing, catch-var initialization, parameter
TDZ guards and bounded finalizer expansion. Class naming/definitions, methods,
regexp, suspending-child creation and safe self-contained for-in remain native
islands. The positive-tier cache identity is v16. These are the current boundaries;
the initial outer-lane island description above records the pre-integration design.

Builds use `scripts/agent-cargo.sh build --bin ferroscript --example tier0_steady
--example native_probe`. Because that wrapper fixes the profile name to `test262`,
the measurement overrides that profile to inherit release, opt-level 3, thin LTO,
debug assertions and overflow checks off, and opt-level 3 for all dependencies
including Jawsm. The CLI/probes are under `target/test262`, built with release
settings. All logs, caches and intermediates remain under this worktree's `target/`.

**Cold-load target remains unmet.** `bench/tier0/e2e.py` uses the same merged CLI
for eager and tiered modes, CPU 10, one compiler thread, `RAYON_NUM_THREADS=1`,
`FERROSCRIPT_QUICK_UNITS=1`, threshold 1000 and three fresh program caches per
mode containing only the shared runtime. Census/native attribution runs separately,
outside the timed windows. The shim, base and workload hashes match the previous
checkpoint. All six loads print exactly `object,object,object,undefined`.

| Cold load | Median user instructions | Median seconds |
| --- | ---: | ---: |
| Matched merged eager | 157,941,522,311 | 15.947 |
| Previous syntax-a checkpoint | 130,423,086,649 | 18.202 |
| Merged outer + syntax-b (`23b5c211`) | 91,216,141,610 | 9.467 |

Instructions fall **42.25% versus matched eager** and **30.06% versus the previous
130.4G checkpoint**. Seconds fall 40.63% versus matched eager and 47.99% versus the
prior series, but shared-host wall times vary: the immediately preceding merge
series measured 8.743 s / 91.660G before the for-in dispatch correction. The final
series above is the reported checkpoint; the earlier scratch series is not pooled
into its three-sample median. This does not meet the 2-second goal.

At load, **12,692 of 15,451 base.js functions start interpreted**, with **2,759
native**. Exactly **one function tiers up**, so **2,760 explicit source functions
(17.86%)** compile natively through load, versus eager's 15,451. The combined unit
has **11,329 native code bodies initially**, plus **8 in the hot batch**; these
machine-body counts include entry adapters, helpers and implicit constructors
and must not be confused with source function counts.

| Native footprint through load | Eager | Merged tiered |
| --- | ---: | ---: |
| Base-attributed native body bytes, actual quick settings | 39,655,450 | 17,517,395 |
| Combined shim/base native body bytes, actual quick settings | 39,824,541 | 17,655,467 |
| Base-attributed Wasm code bytes | 8,765,168 | 3,575,895 |
| Base-attributed native body bytes, historical speed settings | 34,279,293 | 14,651,684 |

The tiered totals include the hot batch's **602 Wasm / 4,571 quick native /
3,792 speed native bytes**. Source attribution includes 250 implicit constructors;
native helper costs remain visible in the census and are not added twice.
The initial unit's **1,761 creation helpers** cost **57,213 Wasm / 275,347 quick
native bytes**; **257 native islands** cost **45,280 Wasm / 237,029 quick native
bytes**. There are zero declaration-pattern helpers after syntax-b integration.

The initial tiered unit has **3,617,678 Wasm code bytes**, **18,288,640 native text
bytes** and **34,736,272 serialized native artifact bytes**. The latter two are
whole-artifact costs, separate from per-function body sizes and the cached runtime.
Its data section is **7,862,608 bytes** versus eager's **1,684,980 bytes**: bytecode,
directories and metadata trade data space for less native compilation. The reported
header/bytecode payload is 5,989,897 bytes and directory 51,372 bytes; these are
components of representations already reported, not independent totals to add.
Cold process peak RSS is **466.1–480.5 MiB tiered** versus **735.0–750.3 MiB eager**.
These peaks combine compilation, live data and native mappings, and are not a
post-GC guest-heap measurement. The standalone class-lifetime control in the
[lane note](tier0-native-islands.md) remains separate evidence.

**Outer IIFE specifically:** 6,547 bindings / 6,203 captured remain independent
of the 512-temporary budget. The real IIFE is still native, now solely because
of **one tagged-template site**. Its attributed native code is **993,127 Wasm /
4,385,432 quick native bytes across 80 machine bodies**. It no longer has joint
class, regexp, iteration, spread or handler blockers. Supporting tagged templates
requires preserving the template object's identity across interpreter/native
promotion; the conservative identity guard remains. The large Scope fixture
proves capacity, but the actual outer IIFE is not yet interpreted.

Remaining blockers in descending **inclusive quick native body bytes** are below.
Weights overlap (especially super/constructors); they are gross opportunities,
not additive savings or predicted wall-time improvements. `selection context`
means a body emitter succeeded but selection/creation context retained native code.

| Blocker | Functions | Wasm bytes | Quick native bytes | Alone functions / Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| Suspension | 185 | 785,288 | 5,911,980 | 182 / 753,500 |
| Super | 1,114 | 1,173,547 | 4,513,407 | 476 / 250,330 |
| Tagged templates | 3 | 994,770 | 4,392,440 | 3 / 994,770 |
| Class constructor context | 1,095 | 1,118,032 | 4,310,626 | 460 / 196,180 |
| Selection/creation context | 890 | 177,968 | 809,893 | 890 / 177,968 |
| Delete | 80 | 128,445 | 680,749 | 72 / 94,186 |
| Native-island completion/context | 20 | 12,444 | 59,424 | 20 / 12,444 |
| Binary operator | 13 | 12,013 | 51,290 | 13 / 12,013 |

Meta-property contexts add 6 overlapping functions / 14,272 native bytes;
one separate parameter environment adds 308 Wasm / 2,368 native bytes. The
for-of, handler, spread, regexp and parameter-initializer categories from the
previous census no longer remain as broad native blockers. For this lane's
outer-IIFE objective, tagged-template identity is the direct next step even
though suspension ranks first in total native bytes.

**Zoo instruction gate passes.** `bench/tier0/steady.py` runs the existing Zoo
instruction drivers at eager and threshold 2, two warmups, three fresh-process
samples and zero-iteration setup subtraction. No wall-score jobs run. All measured
windows have zero interpreter entries and zero compilations.

| Zoo | Eager instructions | Tiered instructions | Change |
| --- | ---: | ---: | ---: |
| RayTrace | 1,528,022,443 | 1,525,625,670 | -0.157% |
| Richards | 1,249,196,222 | 1,304,260,055 | +4.408% |
| Navier-Stokes | 2,139,172,650 | 2,134,922,717 | -0.199% |
| DeltaBlue | 1,444,107,143 | 1,479,020,431 | +2.418% |
| Splay | 1,980,425,886 | 2,000,718,808 | +1.025% |
| Crypto | 1,210,780,977 | 1,211,222,855 | +0.036% |

**Default-off byte identity fails.** The minimal program and all six original
Zoo programs each grow by exactly **63 bytes** versus the preserved lexical
checkpoint hashes. Syntax-b adds the shared `fs_iterator_elision_step` helper
and uses it in native elisions so user result `value` getters are not read.
That semantic correction is retained; this checkpoint cannot claim default-off
output byte identity or invoke its release-perf waiver. The user requested only
the instruction gate and deferred suites; the full release perf gate is also
not run in this measurement-only handoff. Default-off semantic correctness and
the full off/0/infinity/2 matrix remain pending integration validation.

The [merged measurement receipt](benchmarks/tier0-outer-merged-2026-11-05.json)
contains every cold sample, Zoo window, output hash, native configurations,
source-weighted blockers and the outer row. `scripts/agents.py check --path .`,
`git diff --check` and the integration ancestry check pass. No runner, adapter,
gate or protected aggregate ledger changes are included. This is a measurement
checkpoint with correctness explicitly deferred, not a merge-ready correctness
claim. Remaining work is tagged-template identity for the outer IIFE, then the
weighted context/suspension paths, followed by the deferred expanded matrix and
JS corpus at infinity/2 and default-off merge gates.

## Phase 2: generators and async suspension (suspension lane)

Implementation `50db3343`, from `f48a8487`; `agent/tier0-phase1` is an ancestor
and was merged again before the final checkpoint (`Already up to date`). Tiering
remains opt-in. Generator, async and async-generator invocations now own heap
frames containing pc, registers and lexical/handler state. Stable private callbacks
resume that bytecode directly after source-function promotion. Yield, yield-star,
await, return/throw resumptions, yielding finalizers and for-await closing reuse
the existing iterator, promise and async-generator request protocols. Returns
through a suspended array-pattern default also close its iterator; original throws
retain precedence over close errors. Native template/context guards remain.

A frame is **72 bytes**, separate from its callback and saved register array.
The array is allocated once on demand and reused; references are transferred back
to the bounded stack window and cleared from the saved array during execution.
Completion clears frame roots and its callback's captured receiver. Unstarted
async-generator return/throw releases its private continuation without allocating
a replacement Function. No Generator/Scope/Function layout change, per-op host
crossing or unbounded cache is introduced. Native-frame buffer retention remains:
the mixed completed fixture retains equal **377,096 guest bytes** with 1-byte and
64-KiB buffers at infinity, versus a 4,193,792-byte payload delta eager and
4,128,264 bytes at threshold 2. These are post-GC guest measurements, not RSS.
See [the lane note](tier0-suspension.md) for the cost model and remaining costs.

**Targeted correctness passes.** The lighter checkpoint covers the requested
coroutine directories plus async expressions/arrows, Generator/AsyncGenerator
prototypes and for-await-of: **3,135 files / 6,078 shipping variants**, all passing
at both off and threshold 2 with identical passing-set hashes. The full linked JS
corpus is **658/658 at infinity** (4,772,464 entries, zero compilations) and
**657/658 at 2** (5,846 entries / 3,098 compilations), with empty stack windows.
The single failure is the pre-existing native per-iteration class-field capture
in `tier0-statement-islands.js`, reproduced on `f48a8487`, including tiering off.
All **10 suspension JS cases** (five scripts in both compiler configurations)
and the focused boundary/retention checks pass; boundaries cover 0, infinity and
2 with actual interpreter-entry/compilation assertions. The full off/0/infinity/2
Test262 integration matrix was not rerun under the user's lighter checkpoint rule.

**Default-off integration remains red on baseline failures.** The broad run has
305 passing library tests, 2 failures and 16 ignored; 653/654 JS cases; and all
56 selected integration tests passing. It predates the final two JS fixtures,
which are included in the ten-case focused rerun and final linked corpus. Besides
the class-field capture failure, the library still expects the native-child
fixture to select one body, but regexp/handler coverage now selects two. The
reference source reproduces that selection too. This lane leaves Scope storage,
native class capture and the older test assertion to integration; it does not
claim a merge-ready correctness gate.

**Cold-load target remains unmet.** CPU 10, one compiler/Rayon thread, three
fresh program caches per mode containing only the shared runtime. The final
series explicitly sets both `FERROSCRIPT_QUICK_UNITS=1` and
`FERROSCRIPT_LAZY_BOOTSTRAP_TIER=quick`, threshold 1000. The latter is a separate
bootstrap control; QUICK_UNITS alone leaves the lazy bootstrap full. All loads
print exactly `object,object,object,undefined`.

| Cold load, matched quick bootstrap | Median instructions | Median seconds |
| --- | ---: | ---: |
| Matched `f48a8487` tiered reference | 76,189,162,676 | 8.036 |
| Matched candidate eager | 157,826,769,970 | 16.106 |
| Suspension candidate tiered | **63,905,758,277** | **6.641** |

Instructions fall **16.12% versus the matched reference** and **59.51% versus
eager**; wall times fall 17.36% / 58.77%. Shared-host wall times remain indicative.
A separate full-bootstrap series is retained: candidate tiered **71.797G / 6.924 s**
versus eager **157.821G / 14.474 s**. Do not pool the bootstrap configurations or
attribute their difference to suspension. The older 91.216G / 9.467 s receipt is
historical; the matched reference above controls the current comparison.

At load, **12,841 / 15,451 base.js functions start interpreted**, versus 12,692
in the reference. Initially **2,610** are native; one tier-up brings this to
**2,611 explicit source functions (16.90%)**, down 149. Of the 185 old suspension
bodies, **160 now interpret**; 22 retain selection/creation context (826,676 actual
native bytes), two retain delete (39,967 bytes), and one a separate parameter
environment (91,096 bytes). Eleven other bodies remain in the new selection
contexts, explaining why the net source count falls by 149. In particular, already
selected methods stop the existing selection visitor before some coroutine
children; broader selection/fallback work belongs to the context lane.

**Native bytes are verified against actual load artifacts.** The CLI uses a
4-MiB initial GC heap, which changes native code versus the old probe's 8 MiB.
A measurement-only native_probe option deserializes trusted artifacts from this
same build; function sizes exactly match a quick compilation with the CLI's
4-MiB settings. Actual base-attributed native bodies through load are
**12,256,193 bytes**, versus matched reference **14,868,192** and matched eager
**34,759,402**. Combined shim/base native bodies total **12,390,966 bytes**.
The earlier 17.517-MB reference figure used the historical 8-MiB probe settings;
for continuity that configuration gives **12,839,343 bytes** here. Keep the two
representations separate. Runtime/code mappings and guest data are not additive
variants of these source-attributed body counts.

The fixed shared runtime separately grows by **2,957 Wasm bytes / 16 KiB native
text / 27,024 serialized bytes** (candidate totals 1,483,252 / 8,355,840 /
11,984,200). It is cached before the timed cold windows.

The initial unit has **5,958 machine bodies**, **2,996,887 Wasm code bytes** and
**8,013,476 data bytes**. Header/bytecode payload is 6,139,349 bytes, directory
51,968 bytes. Its actual native artifact has **12,931,072 text / 27,366,320
serialized bytes**. The hot batch adds 8 bodies / 602 Wasm / 3,792 native bytes.
Cold peak RSS is **371.7–407.2 MiB tiered**, versus **407.0–433.0 MiB matched
reference** and **732.7–749.0 MiB eager**. Peaks combine compilation, live data,
retained capacity and mappings; they are not steady guest-heap measurements.

Remaining inclusive weights use the actual 4-MiB quick native artifacts. They
overlap and are gross opportunities rather than additive predicted savings.

| Blocker | Functions | Wasm bytes | Native bytes |
| --- | ---: | ---: | ---: |
| Tagged templates | 3 | 992,333 | 4,400,080 |
| Super | 1,114 | 1,172,243 | 4,391,542 |
| Class constructor context | 1,095 | 1,116,836 | 4,142,426 |
| Selection/creation context | 923 | 313,377 | 1,577,241 |
| Delete | 80 | 128,148 | 562,504 |
| Separate parameter environment | 2 | 21,132 | 93,464 |
| Native-island completion/context | 20 | 12,444 | 55,952 |
| Binary operator | 13 | 12,013 | 37,327 |

**Zoo instruction gate passes.** Threshold 2 versus eager, two warmups, three
samples and setup subtraction; every measured window has zero interpreter entries
and zero compilations. RayTrace -0.158%, Richards +4.408%, Navier-Stokes -0.198%,
DeltaBlue +2.418%, Splay +1.027%, Crypto +0.027%.

**Release perf gate passes** against the frozen reference, with the user's
5% instruction/score, 15% compile and 2% output budgets. Worst compile CPU growth
is +1.25%, worst score change -0.52%; every ordinary output grows by 110 bytes
(minimal +0.0114%), so the byte-identity waiver was not used. String scaling is
3.9937. The [checkpoint receipt](benchmarks/tier0-suspension-2026-11-05.json)
contains passing-set hashes, every cold sample, both bootstrap configurations,
actual load sizes, probe configurations, corpus/retention results and perf windows.
Scratch, caches and binaries remain inside this worktree. No push or other
worktree change was made. Integration still needs the baseline class/test fixes,
its deferred full matrix, and the tagged-template/class/context lanes toward the
2-second target.

## Phase 2: tagged templates and remaining contexts (templates lane)

The `agent/tier0-templates` lane starts at `f48a8487`. Tagged-template site
objects now have stable identities shared with native promotions; only their
materialization uses a small native helper. Tag evaluation, receivers,
substitutions and invocation are bytecode. The conservative factory-wide
identity guard is removed. Delete, exponentiation, ordinary new.target,
method-child selection, outward for-in completion and parameter/body environment
separation are implemented in this lane. See [the implementation and cost
note](tier0-templates.md). The final checkpoint below supersedes the development checks.


### Templates/context checkpoint (2026-11-05 UTC)

Production changes through `7f897a26` add tagged-template identity across tiers,
delete, exponentiation, ordinary new.target, method-child selection, outward
for-in completion and parameter/body environment separation. Template tags,
receivers, substitutions and calls are bytecode; a small native helper only
gets the site's frozen strings arrays. Old and new native modules consult a
shared source-site cache once, then retain their existing local-global fast
path. The [lane note](tier0-templates.md) describes ownership and fallbacks.
Tiering remains opt-in; positive-tier cache identity is v19.

**One-shot promotion correction.** Interpreting the actual outer IIFE exposed
an avoidable cost: its back-edge threshold compiled the entire body during its
only invocation, even though there is no OSR. That development batch had
8,784,820 Wasm code bytes / 22,265 machine bodies and a 56,845,592-byte native
artifact. Back-edges now saturate heat; the next entry compiles before running.
The current invocation continues in tier 0. A regression proves 20,000 loop
iterations, one interpreter entry and zero compilations at threshold 2 in both
compiler configurations. Entry threshold 0 and infinity retain their policies.

**Cold-load target remains unmet.** The matched release CLI, CPU 10, one
compiler thread, `RAYON_NUM_THREADS=1`, runtime-only fresh caches, threshold
1000, three samples, and the same shim/base/workload hashes produce:

| Load | Median user instructions | Median seconds |
| --- | ---: | ---: |
| Matched eager | 157,831,888,961 | 15.223 |
| Previous `f48a8487` | 91,216,141,610 | 9.467 |
| Templates/context | **82,653,706,933** | **8.107** |

This reduces instructions **47.63% versus matched eager** and **9.39% versus
f48a8487**. All six loads print `object,object,object,undefined`. Shared-host
seconds remain indicative. An accidentally overlapping census/cold series was
stopped and discarded; it is retained separately and not pooled into these
three-sample medians. Later measurements exclude this worktree's tests from
the measurement CPU and its SMT sibling.

The **real outer IIFE is interpreted through load**: **6,547 bindings / 6,203
captured**, zero attributed native bodies, and no promotion. Initially **13,186
of 15,451 base.js functions** are interpreted and **2,265 native**. One other
46-byte function promotes, so **2,266 explicit base functions (14.67%)** compile
through load. The combined unit has **16,971 initial machine bodies plus 8 in
the hot batch**; these counts include helpers and adapters, not just source
functions.

**Native accounting correction.** `FERROSCRIPT_QUICK_UNITS=1` does **not**
select quick compilation for a lazy bootstrap: `LazyBootstrapTier` defaults to
**Full**, unless its separate override is set. The earlier checkpoint's
17.5-MB "actual quick" label must be read as its explicit opt-none probe
configuration. This checkpoint reads symbols from the actual loaded serialized
ELF; an independent speed-configured native probe matches its body and text
sizes exactly. The historical configurations remain separate:

| Base-attributed native bytes through load | Previous | Current |
| --- | ---: | ---: |
| Actual Full / historical speed configuration | 14,651,684 | **12,162,303** |
| Historical opt-none probe configuration | 17,517,395 | **13,913,997** |

The current actual combined shim/base body total is **12,320,548 native bytes /
2,947,464 Wasm code bytes**, including the hot batch's **3,792 native / 615
Wasm bytes**. Base-attributed Wasm is **2,836,592 bytes**, including 250 implicit
constructors. The initial native artifact has **13,287,424 text bytes /
29,676,464 serialized bytes**. Its **6,592 creation helpers** cost **150,628
Wasm / 583,856 actual native bytes**; **1,660 native islands** cost **432,723
Wasm / 1,667,938 actual native bytes**. These costs are already included in the
totals. The [ELF census helper](../bench/tier0/native-census.py) distinguishes
body symbols from trampolines, alignment and whole-artifact text.

The initial data section is **8,454,212 bytes** (header/bytecode **6,598,461**,
directory **53,348**); these are overlapping representations, not additive
resident totals. The shared cached runtime is separately **1,481,438 Wasm /
11,966,456 serialized native bytes**. Cold process peak RSS is **483.3–526.0
MiB tiered**, versus **735.3–744.5 MiB eager**. This does not establish lower
RSS versus the prior 466.1–480.5-MiB tiered checkpoint, nor a post-GC guest heap
improvement. Compilation, temporary representations and native mappings are
included in the process peak.

Remaining blockers, weighted by **actual Full native body bytes**, are below.
Inclusive weights overlap; native helpers remain visible separately.

| Blocker | Functions | Wasm bytes | Native bytes | Alone functions / Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| Suspension | 185 | 784,241 | 4,969,077 | 185 / 784,241 |
| Super | 1,114 | 1,151,628 | 3,831,817 | 480 / 246,149 |
| Class constructor context | 1,095 | 1,100,445 | 3,653,751 | 461 / 194,966 |
| Selection/creation context | 505 | 95,509 | 381,671 | 505 / 95,509 |

The last category includes 504 translator-held derived-arrow contexts. Tagged
sites, delete, binary operators, island completion/context and parameter
environments are absent as remaining base.js blocker categories. Lexical
new.target arrows keep their conservative native fallback; import.meta belongs
to module execution, where this classic-script tier is not offered.

**Where the remaining instructions go.** `tier0_load_cost` uses acknowledged
process-wide perf windows and paired compiler phase observers. Windows are
fresh processes, three samples per phase. The corrected native window uses
`Module::new`, matching the CLI's Full bootstrap; the initial quick diagnostic
is retained separately. Nested parser/emitter rows are not added to their
parent frontend total. Independent timing medians need not sum to a single
end-to-end wall time.

| Disjoint work | Instructions | Seconds, phase median |
| --- | ---: | ---: |
| Boa syntax + scopes | 3,558,922,277 | 0.537 + 0.091 |
| oxc parse + scopes + bytecode + cleanup | 926,525,730 | 0.188 |
| Remaining Rust native frontend / passes / metadata / encoding | 22,880,907,287 | 3.372 (frontend minus parsers) |
| Wasmtime Full program compilation | **51,547,087,114** | **4.880** |
| Cached runtime/engine load | 62,277,417 | 0.011 |
| Instantiation | 10,110,661 | 0.001 |
| Load execution, runtime helpers and one small promotion | 238,647,774 | 0.031 |
| Other CLI/cache work and cross-run residual | 3,429,228,673 | not isolated |

The complete Rust frontend window is **27,366,355,294 instructions / 4.187 s**.
Within oxc: parsing **205,428,838**, scopes **175,483,376**, and bytecode
emission **526,502,719 instructions**; its enclosing 926.5M window also includes
capture analysis and teardown. The first quick native diagnostic cost
34,386,222,349 instructions / 3.323 s; it is **not** substituted for the CLI's
Full compilation. The remaining 4.15% residual is explicit rather than assigned
to a guessed cause.

The measured Rust frontend plus Wasmtime compilation account for **95.48%** of
the current cold instructions. Interpreter dispatch is not the dominant path
to 2 seconds. The next coverage work is the class/constructor and suspension
lanes. After that, profile shared creation descriptors: 6,592 tiny bridges
represent 38.8% of the initial native function count despite only 583,856 body
bytes, so removing per-site native functions may save compiler work as well as
code. This is a supported follow-up, not a measured prediction of reaching 2 s.

**Zoo instruction gate passes.** Both policies use three warmups and three
fresh-process samples with setup subtraction. Two warmups left one Navier-Stokes
promotion in the timed window after the no-OSR correction; that attempt failed
its compilation check and is retained. The final three-warmup windows all have
**zero interpreter entries and zero compilations**. No gate or driver was changed.

| Zoo | Eager instructions | Tiered instructions | Change |
| --- | ---: | ---: | ---: |
| RayTrace | 1,528,048,820 | 1,525,783,711 | -0.148% |
| Richards | 1,249,044,599 | 1,304,106,902 | +4.408% |
| Navier-Stokes | 2,112,591,496 | 2,113,335,672 | +0.035% |
| DeltaBlue | 1,442,937,938 | 1,478,595,246 | +2.471% |
| Splay | 2,012,832,150 | 2,033,382,647 | +1.021% |
| Crypto | 1,210,638,205 | 1,211,014,589 | +0.031% |

**Correctness is not merge-ready.** The lighter targeted checkpoint selection
contains **1,390 files / 2,376 variants**: templates, optional chaining,
coalesce, labels, delete, exponentiation/compound assignment, new.target,
for-in, method definitions, function-code and default-parameter fixtures.
Shipping off/0/infinity/2 and unoptimized infinity each pass **all 2,376** with
identical passing-set hashes. Four shipping records were written through
`test262-progress.py record`. No full expanded matrix or stratified sample was
rerun under the user's lighter checkpoint rule.

The full linked corpus passes **652/652 cases at infinity** (4,751,436 entries,
zero compilations), and **651/652 at 2** (5,692 entries / 2,700 compilations).
The sole threshold-2 failure is the existing optimized native class-field
iteration capture: the first interpreted call yields 0/1/2, but promoted calls
read the final loop value 3 for all three classes. The ordinary JS suite has
**649/650 cases** with that same default native failure; a saved earlier compiler
reproduces the exact output. The initial library run has **304 passes / 2
failures / 16 ignored**: one is this boundary failure at threshold 0; the other
was a stale native-child fixture whose try/regexp child became interpretable in
syntax-b. That fixture now uses a generator child and retains the original
one-selected-body / three-interpreter-entry proof; its focused library and both
ordinary JS variants pass. Final focused template/context, once-loop and
native-child runs pass **6 cases per threshold**, with **300 entries / zero
compilations at infinity**, and **56 entries / 34 compilations at 2**. The
class-field failure was not rebaselined or removed and remains outside this
lane's storage scope.

**Default output identity passes.** The minimal and six original Zoo Wasm hashes
are byte-identical to f48a8487. The release perf gate is skipped under the user's
explicit identity waiver; this does not make the failing default JS gate green.

The cost audit additionally removes transient named-delete keys and compact
property descriptors on guarded ordinary objects. A 10,000-delete diagnostic
keeps 4-MiB guest capacity in both versions, but changes one minor collection
to zero and guest resident pages **1,372,160 → 929,792 bytes**; zero-iteration
resident pages match at 454,656 bytes. This is a small guest-heap diagnostic,
not a steady process-RSS or total-allocation measurement. Exotic references
retain the existing general helper. The shared template cache retains one
immutable node per evaluated source site, bounded by the Store's script sites;
its current guest layout is 32 bytes (12-byte header, i32, i64, two compressed
references). Its arrays are shared across local module caches. First visits
still search the list, ordinary conversions can allocate, and native bridges
still have per-site code. No Scope/Function wrapper or host crossing is added
per repeated template evaluation.

`agent/tier0-phase1` (f48a8487) was merged before the checkpoint and checked
again before handoff; it remains an ancestor. No other worktree, protected
runner/adapter/gate/aggregate ledger or default policy was changed. The
[checkpoint receipt](benchmarks/tier0-templates-2026-11-05.json) contains raw
samples, exact passing hashes, both native configurations, the outer row and
census, retained failed attempts, default hashes and memory diagnostics.
Remaining work is the native class-field capture fix and integration of the
other coverage lanes, followed by the deferred broader correctness gate and
the still-red 2-second cold target. This is an opt-in checkpoint, not completion
of Phase 1 or a claim that every merge gate passes.

## Phase 2: class and super context checkpoint (2026-11-05 UTC)

This lane starts at `f48a8487`. It interprets named/computed super reads,
calls (including optional, parenthesized and spread calls), writes and updates,
and explicit field-free base/derived constructors. Constructor bytecode preserves
uninitialized-this checks, argument/key evaluation order, new.target, repeated
super calls and completion validation after finally cleanup. Promotion retains
the existing closure, home object, class source and constructor metadata.
Class definitions still use native creation islands, preserving heritage,
computed keys, accessors, static blocks, private names/brands and field ordering.
Constructors containing closures or contextual islands, instance fields/private
context, or derived-arrow cells retain native bodies; regexp literal helpers are
supported. This is a first class/context checkpoint, not full
class bytecode coverage. The positive-tier cache identity is v19.

The checkpoint also corrects native field escape analysis: it enters the field
initializer scope already established by Boa, so delayed instance fields retain
per-iteration lexical cells. The previous eager path returned `3,3,3` for fields
capturing a `for (let i ...)` loop; the regression now returns `0,1,2` across
interpretation and promotion. Constructor identity uses its first translated
function instead of the last inserted module function, which can be a regexp
creation helper. Anonymous-class destructuring defaults use the existing naming
fallback before static initialization. Scope storage and island granularity are
unchanged. Details and intermediate diagnoses are in [the lane note](tier0-classes.md).

**Targeted correctness passes, with an explicit correction rerun.** The four
requested directories in [the class selection](../bench/tier0/classes-test262-paths.txt)
cover **8,542 files / 16,925 variants**. A complete shipping off/2 pair found
32 class-default name regressions. After correcting that guard, all 60 nonpassing
variants were rerun in both modes: **32 passes, 24 runtime failures and 4
unsupported variants**, identically. Replacing those rows yields the same
**16,897 passing variants** in both modes, with passing-set SHA-256
`195937d6cc8b4a18faf125e12ba320fbb0b16fb85611dd5cf29a7cbc73139a80`.
This is a full frozen-binary comparison plus a failure-only correction rerun,
not a claim that one final binary reran all 16,925 variants. Four shipping
measurements were recorded with `scripts/test262-progress.py record`.
The expanded integration matrix is the union of the existing syntax-b manifest
and this class manifest (including `language/computed-property-names`). Its full
off/0/infinity/2 run remains deferred under the user's lighter checkpoint rule.

The final library run passes **305 tests / 16 ignored**; all **56** selected
integration tests pass. The default JS run passes **654 cases**, followed by
**8 passing class cases** covering the new/changed fixtures in both compiler
variants (the final union is 656 cases). The full linked corpus passes **656
cases** at infinity (**4,752,330 entries / zero compilations**) and 2 (**5,729
entries / 2,880 compilations**), with empty register windows afterward. A final
root-lifetime audit clears abandoned superclass constructor/receiver/result
locals on caught exceptions, alongside the existing argument-array clear; the
four focused tier tests rerun successfully after it, including boundaries at
0, infinity and 2 in both compiler modes. No new per-entry context cell,
Function wrapper, host crossing or unbounded cache is introduced. Ordinary
loops retain their fast path; escaping fields pay for the required environments.

**Cold-load target remains unmet.** All final measurements follow the prior
protocol: release-configured agent-wrapper builds, CPU 10, one compiler/Rayon
thread, quick program units, threshold 1000, three fresh program caches per
mode containing only the shared runtime. This worktree's other jobs have
finished for the final series; other host activity remains uncontrolled.
All six loads print `object,object,object,undefined`.

| Cold load | Median user instructions | Median seconds |
| --- | ---: | ---: |
| Matched audited eager | 157,737,952,142 | 15.775 |
| Prior `f48a8487` checkpoint | 91,216,141,610 | 9.467 |
| Class/context checkpoint | 75,688,649,021 | 7.538 |

Instructions fall **52.02% versus matched eager** and **17.02% versus f48a8487**.
The tiered seconds range is 7.429–7.820; the 2-second gate is still red. Earlier
failed/pre-audit series are diagnostic scratch and are not pooled into these
medians. These instruction results are stronger evidence than cross-checkpoint
wall-time comparisons on the shared host.

Initially **13,967 / 15,451 base.js functions are interpreted** and **1,484 are
native**. Exactly one function tiers up: **1,485 explicit functions (9.61%)**
compile natively through load, versus 2,760 previously. The base-attributed quick
native footprint through load is **14,572,098 bytes**, including implicit
constructors and native helpers, down **16.81%** from 17,517,395. Combined shim/base
native bodies total **14,704,458 bytes**; base Wasm code totals **2,795,106 bytes**.
The hot batch contributes **602 Wasm / 4,571 native bytes across 8 machine bodies**.
The initial combined unit has **10,008 machine bodies**, distinct from source
function counts, and **250 implicit constructors** remain native.

The initial unit has **2,836,018 Wasm code bytes**, **15,241,216 native text bytes**
and **30,802,440 serialized native bytes**. Its **1,797 creation helpers** account
for **58,109 Wasm / 281,575 native bytes**; **261 native islands** account for
**45,762 Wasm / 239,457 native bytes**. These are components already included in
source/native totals, not additional bytes. The data section is **8,586,536 bytes**
(previously 7,862,608); the header/bytecode payload is **6,701,963 bytes** and the
directory **56,472 bytes**. This is a data-for-code trade, with metadata retained
for the unit lifetime after promotion.

The separately cached shared runtime is **1,480,903 Wasm bytes**, **8,343,552 native
text bytes**, **11,965,368 serialized native bytes**, plus **1,180,178 metadata
bytes**. Serialized files and text are overlapping representations, not additive
resident-memory measurements. The initially empty register table retains at most
256 KiB plus metadata at its existing 65,536-root limit. Cold peak RSS is
**418.4–430.1 MiB tiered**, versus **743.8–748.2 MiB eager**; those peaks combine
compilation, native mappings and live data, not post-GC guest heap. Captured Scope
storage, JS argument arrays, coercions and semantic allocations remain costs.

The source-weighted remaining blockers use quick native body bytes; inclusive
weights overlap and are not additive savings:

| Blocker | Functions | Wasm bytes | Quick native bytes |
| --- | ---: | ---: | ---: |
| Suspension | 185 | 785,284 | 5,912,527 |
| Tagged templates | 3 | 989,886 | 4,389,944 |
| Constructor context | 260 | 585,330 | 2,225,862 |
| Super calls in native constructor context | 198 | 534,791 | 2,032,920 |
| Selection/creation context | 926 | 183,833 | 835,087 |
| Delete | 80 | 128,358 | 680,517 |
| Native-island completion/context | 20 | 12,438 | 59,304 |
| Binary operator | 13 | 11,994 | 51,226 |

One parameter environment adds 308 Wasm / 2,368 native bytes. Ordinary super
properties and ordinary new.target are no longer direct bytecode blockers.
**259 constructor bodies / 2,223,606 native bytes** are held by the conservative
creation-context guard; the remaining constructor has delete. Auditing plain
nested function creators against the existing Scope ABI is a narrower next step
than adding derived-arrow cells everywhere. Arrows borrowing constructor state
and instance/private initialization still require their own validated context
hooks. The outer IIFE remains native solely for tagged-template identity:
**6,547 bindings / 6,203 captured**, **988,243 Wasm / 4,382,936 native bytes across
79 machine bodies**. Suspension and tagged-template work belongs to the parallel
lanes; this checkpoint does not implement their mechanisms.

**Zoo instruction gate passes.** Two warmups, three fresh-process samples and
zero-iteration setup subtraction; every measured window has zero interpreter
entries and zero compilations.

| Zoo | Eager instructions | Tiered instructions | Change |
| --- | ---: | ---: | ---: |
| RayTrace | 1,528,022,758 | 1,525,624,466 | -0.157% |
| Richards | 1,249,196,215 | 1,304,260,062 | +4.408% |
| Navier-Stokes | 2,139,172,585 | 2,134,922,713 | -0.199% |
| DeltaBlue | 1,444,108,124 | 1,479,021,609 | +2.418% |
| Splay | 1,980,461,893 | 2,000,722,388 | +1.023% |
| Crypto | 1,210,844,132 | 1,211,291,008 | +0.037% |

**Default-off output identity passes against f48a8487:** the minimal and all six
Zoo Wasm hashes match its preserved receipt exactly. The full release perf gate
is skipped under the user's byte-identity waiver. The cloned target's initial
binary was an older seed (the historical 63-byte difference); it was not used
as a matched performance reference. The current audited CLI supplies both cold
controls. `agent/tier0-phase1` (`f48a8487`) was merged before checkpoint gates and
its ancestry is checked again at handoff; test262/trunk is not merged here.

The [checkpoint receipt](benchmarks/tier0-classes-2026-11-05.json) contains all
cold samples, the passing-set composition and hashes, source-weighted census,
fixed/unit footprint breakdown and every Zoo window. Scratch, caches, logs and
full per-function attribution remain inside this worktree. No runner, adapter,
gate or protected aggregate ledger is changed. This checkpoint leaves full class
coverage and the full expanded threshold matrix for continuation, and does not
claim the cold 2-second goal.

### Final merged templates/context checkpoint — 2026-11-05

The templates lane merged `agent/tier0-phase1` at `d06bc112` (class/context
checkpoint) in `75163e8c` before these final gates. Measured release source is
`8b246b86`; its only change after the merge is an exact-output assertion for the
existing template-site fixture. The frozen Test262 CLI is from `75163e8c`.
Positive-tier cache identity is `tier0-classes-templates-v20`. No other worktree,
runner, adapter, gate or protected aggregate ledger was changed. This final
receipt supersedes the pre-merge templates correctness failures above: the
incoming class field iteration-capture fix makes that regression pass.

Tagged template calls now execute in bytecode while native leaf helpers retain
only template-object materialization. Frozen cooked/raw arrays have one identity
per script/site across repeated calls, distinct closures and native tier changes.
UTF-16 positions, invalid cooked escapes, receiver/evaluation order, strict tail
calls and constructor template sites have regressions. Small-path work includes
delete (including optional chains), exponentiation, ordinary new.target,
non-island for-in completion, nested method selection and separate parameter/body
environments. Arrows needing derived-constructor context remain conservative;
import.meta is outside this classic-script tier. The template registry is
Store-owned, one immutable node per evaluated site, with native local-cache hits
on repeat visits; first visits in new modules still search the list. Scope
storage and general fallback granularity were not changed by this lane.

Back-edges now saturate heat and leave promotion to the next function entry.
Without OSR the active invocation cannot use a newly compiled body. This avoids
compiling the outer IIFE during its only invocation; the dedicated 20,000-iteration
regression observes one interpreted entry and zero native compilations at 2.
Long-running single invocations remain interpreted until they return. Zoo needs
three warmups after this policy change: two left a Navier-Stokes compilation in
its timed window. Both eager and tiered controls use three, and every final timed
window verifies zero compilations and zero interpreter entries.

#### Post-merge correctness and performance gates

| Check | Result |
| --- | --- |
| Library | 306 passed, 0 failed, 16 ignored |
| Ordinary JS, default and unoptimized | 660/660 cases (330 scripts) |
| Linked JS corpus at infinity, both compiler variants | 660/660; 4,759,942 interpreted entries, 0 compilations |
| Linked JS corpus at 2, both compiler variants | 660/660; 5,905 interpreted entries, 2,836 compilations |
| Targeted Test262, optimized off / 0 / infinity / 2 | Each 2,376/2,376 variants across 1,390 files; identical passing sets |
| Targeted Test262, unoptimized infinity | Same 2,376/2,376 variants and passing set |
| Default output identity against `f48a8487` | Minimal program and all six Zoo Wasm outputs byte-identical |

The selection is `bench/tier0/templates-test262-paths.txt`: requested optional
chaining, coalesce, templates and labelled statements, plus the touched delete,
exponentiation, compound assignment, new.target, for-in, method, function-code and
default-parameter cases. Shipping Test262 runs used
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`; measurements were recorded with
`scripts/test262-progress.py record`. Passing-set SHA-256 is
`6c0935921536f255f103a64bb79bf48cfbaef93cad047dc5a13ad50479a2f9bc`.
The class and template directory union is checked in as
`bench/tier0/templates-merged-test262-paths.txt` for continuation. The full expanded
matrix and samples were not rerun under the user's lighter checkpoint rule.
The release perf gate is skipped under the explicit byte-identical-output
waiver; it was not run or inferred from Zoo.

| Zoo, three warmups and three measured repetitions | Eager instructions | Tiered instructions | Change |
| --- | ---: | ---: | ---: |
| Raytrace | 1,528,042,160 | 1,525,784,511 | −0.148% |
| Richards | 1,249,044,782 | 1,304,106,902 | +4.408% |
| Navier-Stokes | 2,112,591,499 | 2,113,335,674 | +0.035% |
| DeltaBlue | 1,442,937,932 | 1,478,597,174 | +2.471% |
| Splay | 2,012,846,224 | 2,033,385,055 | +1.020% |
| Crypto | 1,210,401,645 | 1,210,989,679 | +0.049% |

All are within the 5% instruction gate. These are setup-subtracted steady
instruction medians, with the existing benchmark drivers and guards unchanged.

#### Cold load, outer IIFE and latest census

Same frozen release CLI for eager/tiered controls, one pinned CPU (10), one
compiler thread, threshold 1000, three fresh program/native caches, shared
precompiled runtime seeded before timing. Lazy bootstrap uses the CLI's default
**Full** Wasmtime optimization; `FERROSCRIPT_QUICK_UNITS=1` does not change that
bootstrap. This matters when comparing older opt-none native probes with actual
load artifacts. Measurements, phase probes and census ran sequentially; test
workers avoided CPU 10 and its SMT sibling.

| dom-shim.js + base.js cold | Median instructions | Median seconds | Peak process RSS range |
| --- | ---: | ---: | ---: |
| Eager | 157,625,831,030 | 15.1156 | 742.9–751.5 MiB |
| Tiered | **66,792,815,380** | **6.85135** | **468.2–489.9 MiB** |

Tiering saves 57.63% of instructions versus the same-build eager control and
26.78% versus `f48a8487`'s 91.216 G / 9.467 s. Wall time is 27.63% below that
checkpoint, but remains well above 2 s. Of 15,451 explicit base.js functions,
14,502 start interpreted and **949 start native**; one 46-byte source function
tiers up, so **950** source functions compile through load (6.15%). Initial base
code including 250 implicit constructors is 9,602,089 actual native body bytes;
the hot batch adds 3,792, giving **9,605,881 bytes through load**. This is 34.44%
below `f48a8487`'s comparable Full/speed 14,651,684 bytes. Its historical opt-none
17,517,395-byte figure is not a like-for-like native-size baseline.

The combined initial unit has 15,593 machine bodies, 2,162,030 Wasm code bytes
and 9,751,449 native body bytes; through load those become 15,601, 2,162,645 and
9,755,241. Initial ELF .text is 10,612,736 bytes, serialized artifact 26,165,064;
the hot artifact adds 8,192 .text / 21,656 serialized bytes. These differ from
body sizes because they include padding, metadata and trampolines. Native helper
cost remains visible: 6,628 creation helpers use 589,760 native bytes and 1,664
islands use 1,657,494. Header/bytecode is 7,319,183 bytes, directory 58,612, data
9,187,192; these are representations, not additive process RSS measurements.
The fixed shared runtime is separately 1,482,011 Wasm bytes, 8,351,744 native
.text bytes / 11,974,648 serialized bytes. The cold CLI also materializes engine
artifacts outside the source-function census: regex 593,920 .text / 833,928
serialized bytes and Intl 888,832 .text / 1,141,296 serialized bytes. These
artifacts are included in end-to-end instructions and RSS, not in the source
native-body totals. Their individual compile costs were not isolated.

**Outer IIFE specifically:** source `[9415,2668087)`, 6,547 bindings / 6,203
captured, interpreted, **zero compiled outer-body bytes and no outer tier-up**.
The class lane now attributes mini-islands to their enclosing source body, so
the census row's 1,680,876 native bytes must not be mistaken for a native outer
body: it is exactly 4,787 creation helpers (308,343 bytes) plus 1,369 expression
helpers (1,372,533 bytes), totaling 476,779 Wasm bytes / 6,156 helper bodies.
The only load tier-up is `[176937,176983)`. Whole load execution, including the
outer IIFE, DOM shim, drain and that tier-up, takes 240,984,460 instructions /
31.95 ms; this is an upper bound for outer execution, not an isolated IIFE time.
There are 1,531 interpreted entries and one tier-up in every execution probe.

Latest native fallback census, **inclusive actual Full native bytes**, not
source length or serialized ELF size:

| Remaining blocker | Functions | Wasm code bytes | Native body bytes | Native bytes released alone |
| --- | ---: | ---: | ---: | ---: |
| Suspension | 185 | 784,023 | 4,969,508 | 4,969,508 |
| Class constructor context | 259 | 571,256 | 1,895,618 | 170,517 |
| Super call (overlaps constructor context) | 198 | 522,125 | 1,725,101 | 0 |
| Selection context / derived arrows | 505 | 94,204 | 381,452 | 381,452 |

The disjoint fallback bundles are suspension 4,969,508; constructor+super-call
1,725,101; selection 381,452; constructor alone 170,517 bytes. Do not add the
inclusive constructor and super rows. Tagged templates, delete, exponentiation,
parameter environment and the small island-completion cases no longer block any
base.js function. Derived arrow/class construction stays with the class lane;
suspension stays with its lane. Large creation/island helper sets remain a
separate compiler cost even when their owners execute in bytecode.

#### Where the remaining 66.79 G instructions go

`examples/tier0_load_cost.rs` and `bench/tier0/load-cost.py` measure acknowledged
process-wide perf windows, three fresh processes per phase. Child compiler
windows overlap the enclosing frontend; the following instruction accounting
subtracts those subphases. It is not a sum of overlapping timers.

| Component | Instructions | Share of end-to-end | Seconds, separate window medians |
| --- | ---: | ---: | ---: |
| Boa syntax parse | 3.068 G | 4.59% | 0.4852 |
| Boa scope analysis | 0.491 G | 0.73% | 0.0759 |
| Oxc parse/scopes/bytecode and catalog total | 0.950 G | 1.42% | 0.1745 |
| Remaining Rust native frontend/passes/metadata/encoding | 17.291 G | 25.89% | ≈2.3444, subtraction |
| Wasmtime compile of initial lazy unit, Full | 40.612 G | 60.80% | 3.8760 |
| Load cached precompiled runtime and create engine | 0.0625 G | 0.094% | 0.0111 |
| Runtime/unit instantiation and linker setup | 0.0090 G | 0.013% | 0.0010 |
| Execute load script, including its one tier-up | 0.241 G | 0.36% | 0.0320 |
| Unattributed CLI/cache/cross-run residual | 4.068 G | 6.09% | not attributed |

The whole Rust frontend window is 21.800 G / 3.080 s. Oxc's nested instruction
windows are parse 0.2054 G, scopes 0.1755 G, bytecode emission 0.5501 G; its
whole catalog window also includes traversal/metadata. Seconds vary across
separate runs (bytecode samples 0.1804, 0.1707, 0.0846 s), so wall-time medians
are neither additive nor precise attribution. Instructions are stable. The
17.291 G remainder includes native-body compilation and shared passes,
descriptors, names, tables and encoding; it is not an isolated per-function
native-lowering measurement. The 4.068 G residual is explicit, not assigned to
parsing or interpretation by inference.

The frontend plus Wasmtime account for **93.44%** of end-to-end instructions.
The measurements support prioritizing the suspension/constructor native bodies
and the 2.25 MB of creation/island native helpers, then profiling the shared
frontend remainder and CLI/cache residual. They do not support optimizing
interpreter dispatch to obtain the missing 4.85 seconds: all load execution is
only 32 ms. Even the entire Boa+Oxc instruction cost is 6.75%, so parsing alone
cannot close the gap. Template-list first-visit search, per-loop enumeration
state, parameter/body child environments where necessary, and retained script
template arrays are remaining ordinary costs; no per-call template map, array
copy or host crossing was introduced. The earlier named-delete memory sample
is retained in the receipt (guest resident 1,372,160 → 929,792 bytes; minor GCs
1 → 0 for 10,000 deletes, same 4 MiB capacity). It is not a total-allocation or
process-RSS measurement.

The [merged receipt](benchmarks/tier0-templates-merged-2026-11-05.json) contains
all cold and Zoo samples, passing-set hashes, phase instruction/second samples,
outer helper attribution, coverage and footprint. Logs, exact native symbols,
per-function weighted census and caches remain under `target/templates-merged-*`.
Reproduce with `bench/tier0/e2e.py`, `bench/tier0/load-cost.py`,
`bench/tier0/steady.py` (`TIER0_STEADY_WARMUPS=3`) and
`bench/tier0/native-census.py`; all build entrypoints remain
`scripts/agent-cargo.sh`. Tiering stays opt-in; the two-second gate and full
expanded matrix remain continuation work.
Final `scripts/agents.py check --path .`, `git diff --check` and integration
ancestry checks pass; `d06bc112` is still the integration branch head at handoff.

## Phase 2: suspension integration checkpoint

Production implementation `5308754d` merges `agent/tier0-phase1` at `ed5b51ca`;
fixture follow-ups are `76d2d9e3` and `39eaee29`. This incorporates the template
and class/context lanes without changing their Scope storage or selector
ownership. Positive tier-cache identity is v21. Earlier standalone receipts above
remain historical and use their stated source revisions/configurations.

Generator, async and async-generator frames retain their bytecode pc/window,
receiver, original arguments when the creation ABI needs them, completion state
and lexical/handler state. Promotion changes future function entries; private
callbacks resume the saved bytecode directly. The incoming split parameter/body
environment requires one additional saved Scope reference: root cleanup and body
var lookup must remain distinct after resumption. This caches stable environment
identity instead of walking a parent chain on every resume. **Actual frame size
is 80 bytes** (seven i32 fields, nine GC references), up from 72 standalone. The
192-frame mixed probe adds exactly 1,536 bytes. No new Scope is allocated merely
to hold this reference.

Saved register arrays materialize once, at first suspension, and are reused;
their roots are cleared while the stack owns the window. Completion/escaping
exceptions release frame roots. Unstarted async-generator return/throw also
abandons its private continuation without clearing escaped Scope cells. The
store-wide register table has a 65,536-root high-water bound; each window has at
most 512 registers. Remaining costs include frame/callback allocation per cold
coroutine invocation, bounded window copies, protocol result/reaction allocations,
original argument arrays for creation helpers, and native started-frame retention
after promotion. Hot native calls do not allocate interpreter frames.

**Lighter checkpoint correctness passes.**

| Selection | Result |
| --- | --- |
| Shipping Test262 off / 2 | **6,192/6,192 each**, 3,192 files, identical passing sets |
| Linked JS corpus infinity / 2 | **670/670 each**, both compiler variants |
| Ordinary default-off JS | **670/670**, 335 scripts in both compiler variants |
| Default-off library | **308 pass, 16 ignored**, composed full run plus isolated reruns |
| Selected integrations | **56/56**, buffers, CLI, modules, pipeline, benchmark, retained |
| Latest suspension fixtures | **10/10** exact-output cases; two boundary/retention tests pass |

The Test262 manifest is `bench/tier0/suspension-test262-paths.txt`: requested
coroutine directories plus async expressions/arrows, Generator/AsyncGenerator
prototypes, for-await-of and template literals. Passing-set SHA-256 is
`18d1e440a6dd97de1b4bfa8203683e38a1bd474fef35ca02bc836097f23587fe`.
Both shipping reports are recorded with `test262-progress.py record`, tied to the
frozen production binary. Interrupted wider all-lane directory-union attempts
are not checkpoint results. The full expanded off/0/infinity/2 Test262 matrix and
stratified samples were not run under the user's lighter checkpoint rule.

The broad library run passed 302 tests initially. Five cache-process tests could
not reopen their own executable when overlapping build profiles replaced it;
all five pass after builds stop. The sixth failure was the native-child fixture:
its generator had become eligible. A BigInt literal now retains its intended
native boundary; exact stdout is unchanged, and its selection/entry assertions
pass. The full corpus passes at infinity with **4,803,374 entries / 0 compiles**,
and at 2 with **6,291 entries / 2,962 compiles**, with empty register stacks.
Subsequent focused checks cover the latest template-site assertions as well.

Boundaries execute at 0, infinity and 2 with both compiler variants and actual
interpreter-entry/host-compilation assertions. Added integration cases cover
`super` after suspension in generator/async/async-generator methods, body vars
after yield/await when parameter defaults created closures, and exact template
site identity across old suspended bytecode frames and new native calls. These
preserve native template identity rather than recreating arrays on resumption.

**Cold load improves, but the two-second target remains unmet.** CPU 10, one
compiler/Rayon thread, three fresh-process program caches containing only the
precompiled runtime. The workload is unchanged dom-shim.js + base.js + the probe;
all processes print exactly `object,object,object,undefined`. QUICK_UNITS is set
in every mode. The lazy bootstrap is a separate control: full is its default;
quick requires `FERROSCRIPT_LAZY_BOOTSTRAP_TIER=quick`.

| Cold configuration | Median instructions | Median seconds |
| --- | ---: | ---: |
| Matched f48a8487, full tiered | 91,210,311,573 | 8.677 |
| Combined checkpoint, full tiered | 42,610,137,177 | 4.279 |
| Standalone suspension 50db3343, quick tiered | 63,955,152,243 | 6.096 |
| Combined checkpoint, quick tiered | 37,941,822,015 | 3.896 |
| Same-build eager control | 157,731,523,687 | 14.871 |

The matched full-bootstrap comparison reduces instructions **53.28%** and wall
time **50.69%** across the combined lanes. Full CPU time is 4.236 s versus 8.632 s
for the reference, close to wall time. A first full-bootstrap series had nearly
doubled wall times (8.791 / 17.761 s) at stable instruction counts; both series
are retained, rather than pooling the contended measurements. Explicit quick
bootstrap reduces instructions 75.95% versus same-build eager. Its standalone
suspension reference is 50db3343, not f48a8487; those gains include the incoming
class/template lanes. Neither configuration is a claim of reaching two seconds.

The full-repeat process peak is **350.6–357.7 MiB** versus reference
465.5–473.5 MiB; quick is 341.6–356.1 MiB and eager 744.1–752.1 MiB. These are
compile/load process peaks, not steady live guest memory. The completed mixed
interpreter fixture retains equal **377,096 guest bytes** with 1-byte and 64-KiB
payloads. Native eager/promoted frames still retain 64/63 large buffers in that
fixture. All 24 mixed retention samples, object layouts and capacities are in
the receipt.

**Latest census uses actual CLI load artifacts**, with a 4-MiB initial GC heap.
Full and quick initial Wasm bytes are identical; their native compiler settings
and native footprints differ. Base.js has **15,451 source functions**, of which
**14,686 interpret initially** and **765 compile initially**, plus **one tier-up**
through load (**766 source functions compiled**). Initial combined units contain
9,496 defined machine bodies, mainly helper bodies; the tier-up adds 8. Source
function counts and machine-body counts are deliberately separate.

| Native body bytes | Full bootstrap | Quick bootstrap |
| --- | ---: | ---: |
| Base.js initially, including implicit constructors/helpers | 4,650,407 | 5,030,694 |
| Hot unit | 3,792 | 3,792 |
| Base.js through load | **4,654,199** | **5,034,486** |
| Combined units through load | 4,794,927 | 5,327,576 |

Of the original **185 suspension-blocked functions, 184 now interpret**. One
40-byte async child remains under the selector's enclosing-method boundary:
7,086 full / 4,305 quick native bytes. It has no unsupported suspension opcode.
The outer IIFE interprets with zero compiled outer-body bytes; its attributed
native bytes are still creation/expression helpers, not a compiled IIFE body.

| Remaining full-bootstrap blocker, inclusive | Source functions | Native bytes |
| --- | ---: | ---: |
| Constructor creation context | 259 | 1,895,883 |
| Super calls, overlapping constructor context | 198 | 1,725,165 |
| Selection context / derived arrows | 506 | 388,677 |

Do not add overlapping categories. Constructor closure/field hooks and selector
fallback granularity remain owned by the other lanes. Quick helpers alone are
8,368 machine bodies / 2,451,451 bytes, a substantial remaining compilation cost;
profiling and reducing helper compilation is a supported next investigation.
No helper compression, Scope redesign or broader frontend change is attempted
in this checkpoint.

Footprints are separate from process RSS: initial unit Wasm is **11,191,553
bytes**, including **9,376,934 data-section bytes**, **7,507,172 header/bytecode
bytes** and a **59,348-byte directory**. Full native text is 5,537,792 bytes and
serialized module size is 18,778,368; quick text is 6,127,616 and serialized size
19,540,288. The fixed shared runtime is 1,485,038 Wasm / 8,368,128 native-text /
11,997,576 serialized bytes. Serialized images overlap the reported code/data
representations and must not be summed as independent resident memory.

**Zoo instructions pass** at threshold 2: three warmups, three fresh-process
samples and zero-iteration setup subtraction. Every measured window has zero
interpreter entries and zero compilations.

| Zoo | Eager instructions | Tiered instructions | Change |
| --- | ---: | ---: | ---: |
| raytrace | 1,528,048,856 | 1,525,785,714 | -0.148% |
| richards | 1,249,044,789 | 1,304,106,909 | +4.408% |
| navier-stokes | 2,112,591,513 | 2,113,335,675 | +0.035% |
| deltablue | 1,442,937,938 | 1,478,597,191 | +2.471% |
| splay | 2,012,845,970 | 2,033,382,630 | +1.020% |
| crypto | 1,210,708,286 | 1,211,148,693 | +0.036% |

**Release perf passes on repeat** against the frozen f48a8487 compiler, with the
user's fixed 5% instruction/score, 15% compile and 2% output budgets unchanged.
Ten score samples, three compiles and two instruction samples give worst score
−0.116%, worst compile CPU +1.243%, and maximum output growth **110 bytes**
(minimal +0.01135%). The first five-score run failed only Splay's best wall score
−6.865%; median scores differed −0.649% and instruction counts were essentially
equal. That failed report is preserved beside the passing repeat. No byte-identity
waiver is claimed for this lane.

The [combined receipt](benchmarks/tier0-suspension-merged-2026-11-05.json) retains
both cold configurations, both full-bootstrap series, both release perf reports,
all Zoo/retention samples, passing hashes and exact native footprints. Scratch,
logs and caches stay under this worktree's target directory. No runner, adapter,
gate or protected aggregate ledger changes. Remaining checkpoint work is the
full expanded threshold matrix, the cold two-second goal and the costs above.

## Phase 2: shared creators and cold-load costs — 2026-11-05

This lane starts at `ed5b51ca`. Helper-only source `9a9062f6` was measured before
merging `agent/tier0-phase1` at `409f0490` in `c3be8b65`. Final source is
`6a473a2c`; the positive-tier cache identity is
`tier0-suspension-templates-classes-creators-v22`. Incoming suspension gains are
kept separate from this lane's measured changes. Tiering remains opt-in.
Implementation and ownership notes are in [tier0-load-costs.md](tier0-load-costs.md).

Creation sequences now share code after binding/source resolution, with differing
i32 values in immutable site records. Each evaluation still creates a distinct
Function with its original Scope, name, length, source and prototype. Constructor
metadata readers, named-property cache operations and unmatched shapes retain
native fallback. Cache cells assume a fixed key and must not be merged across
varying record keys. Optimized initial units also serialize resolved helper code
indices into their existing data instead of compiling thousands of patch stores.

### Before/after instruction accounting

The old phase probe used the system allocator while the CLI used jemalloc. It
also warmed engine modules by executing the full input as its seed. The corrected
probe installs the CLI allocator, seeds only the shared runtime, and gives every
sample a fresh cache. System-allocator frontend/native windows were
21.800 / 40.614 G; the aligned repeats are 20.627 / 39.561 G. Cold RegExp and Intl
compilation are 2.421 / 3.852 G, leaving 0.229 G for actual load execution. Their
6.272 G cost, offset by about 2.23 G of allocator mismatch, explains the old
4.068 G residual. This is a measurement correction, not a runtime speedup.

CPU 10, one compiler thread, three processes per phase. Nested windows overlap;
the following helper comparison does not sum them. Source and runtime settings
match within this pre-integration comparison.

| Before suspension merge | Before helpers | Shared helpers/code cells |
| --- | ---: | ---: |
| Whole embedding load, instructions | 66.739 G | 61.849 G |
| Rust frontend, instructions | 20.627 G | 19.767 G |
| Initial Full Wasmtime compile, instructions | 39.561 G | 35.548 G |
| Whole-window median seconds | 6.577 | 6.020 |
| Native creation helper bodies | 6,628 | 2 |
| Creation-helper native bytes | 589,760 | 296 |

This bundle saves **7.33%** of load instructions and **10.14%** of initial
Wasmtime compilation. It combines sharing and code-cell serialization; individual
instruction savings for those two parts were not isolated.

Cache-cell placement had another recurring cost: a stale list still named
roughly 14,500 deleted stubs, and every failed lookup scanned all functions for
compatibility with in-place renames. A local set rejects known-absent names;
present names retain the existing lookup, alias and ordering rules. Same merged
binary and JS input, with `FERROSCRIPT_PROFILE_LINEAR_READ_SITES=1` selecting the
old lookup work:

| Merged lookup comparison | Linear missing-name scans | Presence filter |
| --- | ---: | ---: |
| Cache-cell placement instructions | 2.108 G | 0.077 G |
| Cache-cell placement seconds | 0.221 | 0.010 |
| Whole frontend instructions | 13.309 G | 11.277 G |

The frontend saving is **2.032 G**
(**15.27%**).
The emitted Wasm is unchanged by this diagnostic opt-out.

### Integrated load gate and remaining costs

The final guard revision repeats the cold CLI load and principal phase windows.
Page and all six Zoo unit Wasm outputs are byte-identical to the prior measured
revision, so its detailed census and Zoo measurements remain applicable.
End-to-end CLI loads use three fresh program/native caches and only a seeded
shared runtime. Seconds are indicative on the shared host; instructions are the
primary measure.

| Cold configuration | Median instructions | Median seconds | Peak process RSS |
| --- | ---: | ---: | ---: |
| Same-build eager CLI | 157,625,929,823 | 14.575 | 743.1–746.5 MiB |
| Full tiered CLI | **34,995,556,398** | **3.564** | 336.9–354.4 MiB |
| Bowser quick configuration, embedding total window | **29,868,113,522** | **2.988** | not sampled |

The **two-second gate remains unmet**. The integration receipt before this lane
was 42.610 G / 4.279 s, with a 4-MiB heap; this CLI repeat uses its default 8 MiB.
The 66.79 G starting checkpoint also predates suspension support, so its entire
reduction must not be credited to this lane.

Bowser configuration follows `native_probe`: opt-level none, backtracking,
no inlining, epochs and no fuel, with 1-MiB initial heap and its stack settings.
It is a host-configuration probe, not a Bowser application measurement. Hot
promotions retain Full optimization. The CLI's existing default bootstrap policy
is unchanged.

| Disjoint Full load component | Instructions |
| --- | ---: |
| Boa parse plus scopes | 3.458 G |
| Oxc parse/scopes/bytecode catalog | 0.928 G |
| Other Rust frontend | 6.894 G |
| Initial Full Wasmtime compile | 17.147 G |
| RegExp engine compile | 2.392 G |
| Intl engine compile | 3.844 G |
| Load execution after subtracting engines | 0.229 G |
| Cached runtime/engine creation plus instantiation | 0.062 G |

Principal windows were repeated on the final guard revision; other component
windows are from byte-identical `0d6be6fe`. Independent medians need not sum
exactly. Within the remaining frontend, body passes are 3.280 G, native lowering
0.699 G, encoding 0.490 G and cache-cell placement 0.077 G; the rest is selection,
placement, metadata, tables, cleanup and encoding setup. Boa is still eager:
selection, early errors, native bootstrap/islands and creation/source metadata
still consume its AST. Deferral needs an Oxc-produced replacement for those
contracts and equivalent validation; emptying unparsed bodies would be incorrect.

### Native census and memory

Base.js has 15,451 explicit source functions: **14,686 start interpreted**, **765
start native**, and one 46-byte function tiers up. Thus **766 source functions**
compile through load. There are **2,796 initial machine bodies**, plus 8 in the
hot unit; these counts include helpers and implicit constructors. The outer IIFE
still has 6,547 bindings / 6,203 captured, zero native outer-body bytes and no
outer promotion. Its attributed 1,371,818 native bytes are helper bodies.

| Actual body bytes through load | Full CLI | Bowser quick host |
| --- | ---: | ---: |
| Initial combined unit | 4,106,734 | 4,612,043 |
| Full hot unit | 3,792 | 3,950 |
| Total compiled body bytes | **4,110,526** | **4,615,993** |

All **6,701 creation sites** use two native bodies / **296 native bytes**, with
**80,412 site-record data bytes**. There are still **1,667 native expression
islands / 1,656,614 Full native bytes**. The initial unit is 10,797,084 Wasm bytes,
including 1,115,358 code bytes and 9,457,340 data bytes; header/bytecode remains
7,507,172 bytes, directory 59,348. Initial Full ELF text is 4,415,488 bytes and
serialized size 16,606,536; the hot artifact adds 8,192 / 21,656. These are
representations that overlap, not additive resident memory.

Fixed shared runtime is separately 1,485,078 Wasm / 8,368,128 native-text /
11,997,576 serialized bytes. Fixed RegExp and Intl artifacts are respectively
593,920 / 888,832 text and 833,928 / 1,141,296 serialized bytes. Cold engine
compilation remains in the load gate; precompiling those fixed assets would have
to account for their work at provisioning/startup instead. Compile/load RSS
ranges overlap the preceding integration receipt: reduced native code and
metadata do **not** establish an isolated RSS improvement. Site records add no
GC roots or per-call allocations. Shape maps, patch vectors and the name filter
are compilation-local; the filter holds one shared Name handle per defined
function. Temporary helpers are still lowered and processed before sharing.

| Remaining blocker, inclusive Full native bytes | Functions | Bytes |
| --- | ---: | ---: |
| Constructor creation context | 259 | 1,895,883 |
| Super call, overlapping constructor context | 198 | 1,725,165 |
| Selection context / derived arrows | 506 | 388,677 |

Do not add the overlapping constructor/super rows. Remaining native island state,
constructor/selection contexts, eager Boa and temporary-helper passes are the
next costs. Scope storage, fallback granularity and class/suspension constructs
were not implemented by this lane.

### Checkpoint correctness

| Check | Result |
| --- | --- |
| Library on final guard revision | 308 passed, 0 failed, 16 ignored |
| Ordinary JS, default + unoptimized | 672/672; off emitter unchanged by later sharing guard |
| Expanded helper fixture, both whole-module variants | 2/2, rerun after adding cache-key coverage |
| Full linked JS at infinity, both variants | 672/672; 4,803,804 interpreted entries, zero compilations |
| Full linked JS at 2, both variants | 672/672; 6,347 interpreted entries, 2,994 compilations |
| Targeted shipping Test262 off / 0 / infinity / 2 | Each 2,536/2,536, across 1,470 files |
| Targeted unoptimized infinity | Same 2,536/2,536 and passing set |

Selection is `bench/tier0/load-costs-test262-paths.txt`: the existing syntax,
labels, template, parameter and function-code paths plus Function.prototype
`toString`. Passing-set SHA-256 is
`12d77e11031aec0b3d3253a14d2d3f4e635f401ebc659d360a03f8c5573076c1`.
Shipping runs were recorded with `scripts/test262-progress.py record`; the
unoptimized run is diagnostic and is not recorded as shipping configuration.
The local wrapper's initial argument-order error was corrected before the
linked-corpus runs; it was not a product test failure.

All six warmed Zoo instruction comparisons remain within 5%; the largest is
Richards **+4.4085%**. Each measured window has zero compilations and interpreter
entries. Minimal and all six default Zoo outputs match the merged integration
receipt exactly; the inherited 110-byte suspension change is already gated
there. This lane uses the user's byte-identity waiver and does not claim another
release perf run. The expanded whole Test262 matrix and samples remain deferred
under the lighter checkpoint rule.

The [receipt](benchmarks/tier0-load-costs-2026-11-05.json) retains before/after
phase samples, same-binary lookup controls, cold repeats, default/unit byte
identity, native footprints, passing-set hashes and Zoo counters. Scratch and
logs are under `target/load-costs/`. Reproduce with the documented agent-wrapper
release overrides, `load-cost.py`, `e2e.py`, `steady.py` and `native-census.py`.

Handoff boundary: `agent/tier0-phase1` advanced to class-context head `363b49c2`
after this checkpoint's gates. This branch includes the tested `409f0490`
snapshot; the newer class merge is next-checkpoint work and is not covered by
the load/correctness numbers above.
## Class-context continuation checkpoint (2026-11-05)

The class lane continues d06bc112 and merges integration 409f0490 before its
final gates. Semantic head **5fbebb94** includes constructor closures, shared
instance initializer hooks, lexical derived-this cells and the suspension merge;
subsequent changes are documentation and one corrected code comment. Detailed
implementation and remaining boundaries are in [tier0-classes.md](tier0-classes.md).
Tiering remains opt-in. This lane does not redesign Scope storage or selection
fallback granularity.

**Cost and implementation.** Constructor closures no longer force their owner
native. Ordinary creations reuse the existing ABI. A derived constructor creates
its lexical context cell only when a contextual arrow needs it: three slots for
lexical reads, six only for arrow super calls. Lexical-this TDZ, successful super
binding, exceptions and retained arrows share this state across promotion.
Explicit constructors with instance elements use one native initializer hook per
source constructor, shared with the promoted constructor. Private definitions,
brands, computed keys and element order use the existing class machinery. Static
fields/blocks keep native class evaluation. Field scopes are created only when
initializer code needs them; literal fields preserve shape installation. The
compiler's existing capture fixed point retains delayed field references.

The body header is 36 bytes, adding four bytes per interpreted source function.
Initializer-bearing constructor descriptors alone add a four-byte pointer to the
original immutable record, which stays valid after further unit linking.
Function remains 48 bytes. Hooks reuse the empty JSArgs singleton, add no Function
wrapper or argument copy, and use no new unbounded cache. Derived context cells
and field scopes follow ordinary closure reachability. Constructors cannot
suspend; suspension owns header bits 8/9 and derived context uses bits 10/11.

**Correctness: lighter checkpoint.** The shipping, optimized class/private/super/
field/with selection has **3,311 files / 6,406 variants**. Tiering off and threshold
2 have identical **6,378 passing variants**, 24 runtime failures and four
unsupported variants; no previously passing variant in the earlier class
checkpoint's overlapping selection is lost. Passing-set SHA-256 is
`a24c9d88eec02e80b426c908151f2f47d85d0b0a39ac91d7b0fa3da0395894cd`.
Reports are recorded using test262-progress.py into new measurement files.
Remaining native failures include private direct eval, private-field assignment
order and repeated super initialization; these fail identically with tiering off.

The final default-off gate passes **308 library tests** (16 ignored), **672 JS
cases** (336 scripts, default and unoptimized compiler variants), and **56 selected
integration tests**. The library includes exact class-context stdout and selection
assertions at thresholds **0, infinity and 2**, with actual interpreter entries,
host compilations and empty register stacks. Both-variant full linked corpus:

| Threshold | Cases | Interpreter entries | Compilations | Failures |
| --- | ---: | ---: | ---: | ---: |
| Infinity | 672 | 4,804,058 | 0 | 0 |
| 2 | 672 | 6,379 | 3,007 | 0 |

The full expanded off/0/infinity/2 Test262 matrix and stratified samples were not
run under the user's lighter checkpoint rule. The targeted shipping runs use
FERROSCRIPT_AGENT_TEST_OPTIMIZED=1. Seven default-off output hashes (minimal and
six Zoo scripts) match the integration 409f0490 receipt byte for byte, so the
user's output-identity waiver skips a new release perf gate. That comparison is
to 409f0490, whose repeated release perf passed, not to f48a8487 or d06bc112.

**Cold load: target still unmet.** Same dom-shim.js + base.js + check workload,
CPU 10, one compiler/Rayon thread, QUICK_UNITS=1, default **FULL** lazy bootstrap,
default threshold 1000. Three fresh program caches per mode contain only the
matching runtime. Every process prints `object,object,object,undefined`.

| Series / mode | Median instructions | Median seconds |
| --- | ---: | ---: |
| Initial eager control | 158,084,905,917 | 14.714 |
| Initial tiered | 34,486,733,365 | 4.041 |
| Repeat eager control | 158,093,492,638 | 15.773 |
| Repeat tiered | **34,484,453,956** | **3.670** |

The initial tiered times range 3.750–4.194 s, so a second series was run and is
retained separately: 3.643–3.709 s. Instructions agree closely between both
series. The repeat uses 78.19% fewer instructions than its eager control and
19.07% fewer than the integration's recorded 42.61G full-bootstrap load. The
latter is a comparison with the earlier receipt, not a concurrent matched binary
run. No two-second success is claimed. Across both series process peaks are
338.9–360.1 MiB tiered and 738.5–748.2 MiB eager; these include compilation,
loading, live data and temporary memory, not steady guest memory.

**Latest actual-artifact census.** Of **15,451 base.js source functions**,
**14,940 interpret initially** and **511 compile initially**. One source tier-up
adds 3,792 native bytes, making **512 compiled source functions through load**.
The initial combined unit has **10,095 defined machine bodies** and the hot unit
adds eight; source functions and helper/machine bodies are separate counts.

| Native body bytes | Bytes |
| --- | ---: |
| Base.js initially, including synthetic constructors/helpers | 2,968,855 |
| Base.js through load | **2,972,647** |
| Combined units through load | 3,116,569 |
| Creation helpers (7,593 bodies) | 750,198 |
| Expression helpers (1,669 bodies) | 1,647,555 |

Base.js emits no instance-field initializer hooks in this workload; those hooks
are exercised by the boundary fixture and Test262 selection. Of the integration
checkpoint's 259 constructor-blocked functions, **254 now interpret**.

| Remaining blocker, inclusive | Source functions | Native bytes |
| --- | ---: | ---: |
| Selection context / derived arrows | 506 | 392,894 |
| Constructor island / class / super-call context (same five) | 5 | 69,951 |

The three names in the last row overlap completely; do not add them. The outer
IIFE interprets: its attributed 1,668,761 native bytes are helpers, not a compiled
outer body. The remaining 9,262 creation/expression helpers total **2,397,753
native bytes**, about 77% of initial combined body bytes. Profiling their compile
cost and reducing helper compilation is a supported next investigation. Private
accesses inside bodies, contextual derived-arrow bodies, implicit constructors
and contextual native islands retain native fallback. Arrow-super classes with
instance elements keep the existing syntax restriction. Duplicate lowering of
an initializer-bearing constructor keeps its second body native to preserve
computed-key identity. No broader fallback/Scope rewrite is attempted here.

**Memory and code representations.** Initial Wasm is 11,161,866 bytes, including
9,865,140 data bytes, 7,992,969 header/bytecode bytes and a 60,364-byte directory.
Its full native text is 3,899,392 bytes and serialized image 16,743,680 bytes.
The hot unit is 3,144 Wasm / 8,192 native-text / 21,656 serialized bytes. The
fixed shared runtime is 1,485,503 Wasm / 8,376,320 native-text / 12,010,096
serialized bytes; regex and Intl engines are separately listed in the receipt.
Serialized images overlap code/data representations and must not be added as
independent resident allocations. Unit metadata, captured lexical cells,
argument arrays, coercions and retained register capacity remain costs. The
class-island retention check passes at 0/infinity/2: interpreter payload-dependent
growth is bounded by 4 KiB and promotion does not exceed eager plus 4 KiB. Native
class lexical cells still retain unused buffers. This checkpoint does not claim
new exact guest-heap or steady-RSS measurements.

**Zoo instructions pass** with threshold 2, three warmups and three fresh-process
samples, subtracting the zero-iteration setup. Every measured window has zero
interpreter entries and zero compilations.

| Zoo | Eager instructions | Tiered instructions | Change |
| --- | ---: | ---: | ---: |
| raytrace | 1,528,048,822 | 1,525,783,157 | -0.148% |
| richards | 1,249,044,603 | 1,304,106,910 | +4.408% |
| navier-stokes | 2,112,591,495 | 2,113,335,680 | +0.035% |
| deltablue | 1,442,937,594 | 1,478,597,142 | +2.471% |
| splay | 2,012,933,396 | 2,033,464,938 | +1.020% |
| crypto | 1,210,679,549 | 1,211,025,271 | +0.029% |

The [checkpoint receipt](benchmarks/tier0-classes-context-2026-11-05.json)
retains both cold series, all Zoo samples, native footprints, default-off output
hashes, known nonpassing paths and passing-set/report hashes. Final checks include
agents.py check and git diff --check. No protected runner, gate, adapter or
aggregate ledger edits. All scratch stays in this worktree's target directory.

## Phase 2: combined class contexts and shared creators — 2026-11-05

Merge **`7f561915`** combines this lane's `4dfe215d` checkpoint with integration
**`363b49c2`**. The conflicts preserve shared creation helpers, missing-name lookup
filtering, initializer descriptor bounds and stable constructor ids in the
generic ABI. The positive-tier cache identity is
`tier0-classes-context-creators-v32`. Subsequent `33de5f6d` / `9efafd44` changes
add optional helper ownership/entry diagnostics; they add no production runtime
optimization. The uninstrumented diagnostic example emits exactly the merge's
initial unit: SHA-256
`20350f2b842e9c66fad40eef3e09866bd62c79d5be8e610bc2e94857a05751cc`.

### Combined measurement before further work

CPU 10, one compiler/Rayon thread, three fresh program caches containing only
the matching precompiled runtime. Full is the CLI's unchanged lazy-bootstrap
policy. The quick-host probe follows Bowser's existing none/backtracking,
no-inlining, epoch/no-fuel, 1-MiB initial-heap settings; it is not a Bowser
application measurement. Full CLI retains its default 8-MiB initial heap.
Every load prints exactly `object,object,object,undefined`.

| Cold configuration | Median instructions | Median seconds | Peak process RSS |
| --- | ---: | ---: | ---: |
| Same-build eager CLI | 158,098,285,418 | 14.459 | 739.4–753.9 MiB |
| **Combined Full tiered CLI** | **26,339,704,781** | **2.775** | 334.4–360.8 MiB |
| **Combined Bowser quick-host total window** | **22,553,685,371** | **2.399** | not sampled |

These are the requested immediate combined-merge results, before the diagnostic
continuation. Compared with this lane's preceding receipt, Full instructions
fall from 34.996 G and quick-host instructions from 29.868 G. Those gains combine
the incoming class work with this lane's creation sharing; they are not an
isolated attribution to either. Seconds remain indicative on the shared host.
**Neither configuration reaches the two-second target.**

The independent Full embedding windows below repeat on the diagnostic example
with counters disabled. Its 26.298 G / 2.712 s total differs from the CLI window
by cache/publication/host work. Nested windows are subtracted rather than added;
independent medians need not sum exactly.

| Disjoint Full embedding component | Instructions |
| --- | ---: |
| Boa syntax | 3.017 G |
| Boa scopes | 0.443 G |
| Oxc parse/scopes/bytecode/catalog | 0.954 G |
| Other Rust frontend | 4.729 G |
| Initial Full Wasmtime compilation | 10.627 G |
| Cold RegExp compilation | 2.392 G |
| Cold Intl compilation | 3.844 G |
| Execution after subtracting engines | 0.230 G |
| Runtime/engine creation, instantiation and remainder | 0.063 G |

The frontend totals 9.142 G; body passes cost 1.784 G, native lowering 0.560 G,
creator sharing 0.169 G and read-site placement 0.035 G. These are nested parts,
not extra disjoint rows. Boa is still eager. Avoiding its full 3.460 G requires
replacing its early errors, selection, native-island metadata, source metadata
and capture contracts with equivalent Oxc outputs; scope analysis alone is
only 0.443 G. Emptying unparsed bodies would be incorrect. Fixed engine native
assets could move their 6.235 G to explicit provisioning, but that work must be
reported there; it remains included in this cold-load gate. No provisioning or
host compiler policy is changed. Sampling with `perf record` was rejected by
host perf-event permissions; acknowledged `perf stat` windows succeeded. No
host settings were modified, and no sampling-based conclusion is claimed.

### Actual-artifact census and lighter correctness

Base.js has **15,451 explicit source functions**: **14,940 interpreted initially**,
**511 native initially**, and **one source tier-up**, making **512 compiled
through load**. Initial combined units contain **2,992 machine bodies /
2,353,344 native body bytes**; the hot unit adds **eight / 3,792 bytes**. Thus
combined native bodies through load total **2,357,136 bytes**. Source-function
counts and machine/helper-body counts are separate.

| Remaining initial helpers | Native bodies | Native bytes |
| --- | ---: | ---: |
| Creation helpers | 491 | 83,426 |
| Native expression/declaration islands | 1,669 | 1,647,555 |

Creation sharing removes 7,102 helper bodies; 7,104 records occupy 85,248 data
bytes. The outer IIFE still interprets. The remaining source blockers are
506 selection/derived-arrow contexts, 392,894 inclusive native bytes, and five
constructor-island/class/super contexts, 69,951 bytes. The latter categories
name the same five functions and must not be added together. The class lane
owns those constructs; this checkpoint does not change them.

Initial unit Wasm is **10,735,725 bytes**, including **588,300 code** and
**9,950,388 data bytes**. Header/bytecode is **7,992,969 bytes**, with a
**60,364-byte directory**. Full initial native text is **2,674,688 bytes** and
serialized image **14,398,936 bytes**; the hot image adds 8,192 / 21,656 bytes.
These overlap the body/data representations and must not be added as resident
memory. Process peaks overlap the preceding receipt: there is no isolated
steady-RSS improvement claim. No Scope storage, queue, retained GC root or
per-call object is added to production by the diagnostic continuation.

| Lighter checkpoint check | Result |
| --- | --- |
| Linked JS infinity, default + unoptimized | **674/674**; 4,804,446 entries, zero compilations |
| Linked JS 2, default + unoptimized | **674/674**; 6,421 entries, 3,037 compilations |
| Targeted unoptimized Test262 at 2 | **2,536/2,536**, 1,470 files |
| Targeted shipping Test262 at 2 | **2,536/2,536**, same passing set |
| Default-off minimal + six Zoo Wasm outputs | **All byte-identical** to the already gated integration receipt |

The targeted manifest remains `bench/tier0/load-costs-test262-paths.txt`, including
optional chaining, coalesce, templates and labels. Passing-set SHA-256 remains
`12d77e11031aec0b3d3253a14d2d3f4e635f401ebc659d360a03f8c5573076c1`, identical
to the preceding checkpoint's off/0/infinity/2 selection. Shipping threshold 2
is recorded with `test262-progress.py record`, tied to frozen merge source
`7f561915`. The full expanded threshold matrix and samples are deferred under
the lighter checkpoint rule. No full library or ordinary JS rerun is claimed;
the linked corpus covers both compiler configurations. The user byte-identity
waiver skips a new release perf gate.

All six warmed Zoo instruction comparisons pass at threshold 2, with three
warmups, three fresh-process samples and zero-iteration setup subtraction.
Every measured window has zero interpreter entries and zero compilations.

| Zoo | Instruction change |
| --- | ---: |
| RayTrace | -0.14810% |
| Richards | +4.40835% |
| Navier-Stokes | +0.03523% |
| DeltaBlue | +2.47129% |
| Splay | +1.02069% |
| Crypto | +0.02939% |

### Native-island execution and next work

The new helper census joins construct ownership to the **uninstrumented actual
native artifact**. A separate disposable module adds four i64 global operations
at each island entry. Its exact-output checks pass for `tier0-native-islands`
and `tier0-shared-creators` at infinity and 2; all four runs observe executed
native helpers. Instrumented modules supply invocation counts only, never
native footprint, cold instructions or timings. The 1,669 counters occupy
13,352 non-GC bytes for that diagnostic Store and add no per-entry allocation,
wrapper, decoded object or host crossing. Normal probe mode borrows the original
Wasm without copying or reencoding it. Optional ownership JSON is bounded by
the unit's helpers and released after writing; ordinary compilation retains no
new diagnostic mirror.

| Initial island kind | Bodies | Full native bytes | Bodies entered at load | Native bytes never entered |
| --- | ---: | ---: | ---: | ---: |
| Class-binding declaration | 1,095 | 1,161,772 | 1,095 | 0 |
| Class assignment | 91 | 170,928 | 91 | 0 |
| Class expression | 13 | 6,533 | 13 | 0 |
| Native for-in statement | 62 | 247,908 | 1 | 244,962 |
| RegExp literal | 242 | 32,835 | 69 | 23,490 |
| Suspending function creation | 149 | 16,946 | 103 | 6,131 |
| Object methods/accessors | 14 | 9,490 | 4 | 7,689 |
| Template object | 3 | 1,143 | 1 | 785 |

**All 1,199 class islands execute at load**, accounting for **1,339,233 native
bytes / 81.3% of island bytes**. Across all islands, 1,377 bodies enter 1,403
times; 292 bodies / **283,057 bytes (17.2%)** never enter. First-execution
deferral therefore cannot avoid the dominant class-island work in this workload.
283 KB is only a gross footprint opportunity before thunk/metadata costs, not
a measured compile-instruction or wall-time saving. Most of it belongs to
61 never-entered native for-in helpers, whose fallback granularity remains
owned by the outer lane. A preliminary Wasm byte-pattern scan suggested
61 KB of regexp-bearing code but could not distinguish standalone sites from
enclosing code. Exact ownership gives standalone RegExp 33 KB. No regex-cache
redesign was made on that unsuitable attribution.

The next focused experiment is **shared/generic class-binding helper code**,
while preserving all per-evaluation class/Function identity and per-site state.
The existing fast path deliberately excludes declaration islands: their fourth
frame argument carries a Scope for initialization. Replacing it with an i31
record pointer would be incorrect. A separate record operand/ABI, or a compact
runtime creation recipe with the correct general fallback, needs validation.
Sharing after source resolution and cache-cell placement may permit code-index,
source and key immediates to become site data while keeping every original
property-cache cell paired with its fixed key. This is a proposed experiment,
not a claim that 1.339 MB is all reducible or that a fifth-argument ABI is already
supported. Do not remove constructor/private/derived-arrow context guards owned
by the class lane, or introduce an allocating wrapper per island entry.

Boa replacement and explicit fixed-engine provisioning follow that experiment
in measured priority. The common fixed runtime is separately **1,485,543 Wasm /
8,376,320 native-text / 12,010,096 serialized bytes**. Full RegExp and Intl text
are **593,920 / 888,832 bytes**, serialized **833,928 / 1,141,296 bytes**. These
are overlapping representations, not extra resident-memory totals. The
Bowser-configured initial unit has **2,726,476 native body bytes**; the hot unit
adds **3,950**, totaling **2,730,426**. Its support host does not publish promoted
modules, so hot bytes follow the preceding method: the actual CLI load's hot
Wasm is recompiled at Full with no fuel, epochs and no inlining. Initial Bowser
native bytes come directly from its serialized load module. Base-attributed
Full native bodies through load, including synthetic constructors/helpers, are
**2,306,849 bytes**; the combined 2,357,136-byte total above also includes the shim.

The [combined receipt](benchmarks/tier0-load-costs-merged-2026-11-05.json) retains
all cold repeats, phase windows, exact native footprints, ownership and entry
rows, passing hashes, Zoo windows and instrumentation checks. Reproduce with
`e2e.py`, `load-cost.py`, `native-census.py` and `helper-census.py`; set
`PROBE_HELPER_COUNTS=PATH` only on the diagnostic load-cost example and pass its
JSON to `helper-census.py --counts`. Builds still use the agent wrapper and
release overrides documented in the preceding checkpoint. Scratch stays under
`target/load-costs2/`. No runner, adapter, gate or protected aggregate ledger
changes; final agents.py and diff checks pass.

**Checkpoint boundary:** integration advanced from the explicitly requested
`363b49c2` to **`03b353d1`** during these frozen-binary measurements. This
checkpoint's merge and gates cover `363b49c2`; they do not claim the later
private/remaining-context changes. Under the user's stop-at-checkpoint rule,
the next session starts by merging `03b353d1`, repeats the combined cold/light
gates, then experiments with sharing class-binding islands. The original
combined number above remains the requested pre-continuation result.
## Class-completion checkpoint (2026-11-05)

Semantic commits **c07a416f** and **7ec5b267** continue 363b49c2; merging
`agent/tier0-phase1` before the final checkpoint reports already up to date at
**363b49c2**. This finishes the class lane's remaining source body contexts.
Tiering stays opt-in. Scope storage and helper compression remain outside this
lane. Implementation, promotion details and development corrections are in
[tier0-classes.md](tier0-classes.md).

Private read/write/in bytecode resolves each private reference once to immutable
class depth/slot operands, using the existing environment/brand/accessor helpers.
Calls, optional access, compound updates and pattern targets preserve their
receiver and evaluation order. Derived arrows share the native lexical-this cell
and its TDZ, new.target and escaped-super binding. Ordinary super arrows preserve
home objects without acquiring a derived cell. Constructor islands borrow the
same context; declaration islands that observe new.target carry it separately
from their fourth, function-var-Scope ABI operand. Promotion reconstructs small
lexical parse shells with shared private layouts, including private callables
whose bodies never access private names. Function identity/source and existing
class-side initialization hooks survive promotion. Cache identity is v33.

**Lighter checkpoint correctness passes.** The expanded class/private/super/
field/with selection now includes arrows, async arrows, new.target and optional
chaining in `bench/tier0/classes-complete-test262-paths.txt`.

| Check | Result |
| --- | --- |
| Optimized Test262 off / 2 | **7,235 / 7,263 each**, 3,766 files, identical passing sets |
| Previously passing overlapping variants | **Zero lost** against 363b49c2 |
| Default-off library | **308 pass**, 16 ignored |
| Default-off JS, both compiler variants | **674 / 674**, 337 scripts |
| Selected integrations | **56 / 56** |
| Linked JS, infinity / 2 | **674 / 674 each**, both compiler variants |

Test262 retains the same 24 runtime failures and four unsupported variants;
passing-set SHA-256 is
`04f6be2eaf463f1a62772b5bdc35ea7223911ddd16a2f1d66850b0a3c9d56c06`.
Both optimized reports use the frozen release CLI and were recorded through
`test262-progress.py record`. Infinity records **4,805,264 interpreter entries /
zero compilations**; threshold 2 records **6,561 entries / 3,083 compilations**.
Every corpus window is empty afterward. Library boundaries exercise 0/infinity/2
in both compiler variants with selected private/method/constructor/arrow spans,
exact stdout, context descriptor round trips and actual entry/compile assertions.
They include nested private scopes, private accessors/calls/brand checks, optional
access, escaped derived arrows, ordinary super arrows, no-access private methods,
and contextual constructor/declaration islands.

The full expanded off/0/infinity/2 matrix and stratified samples were **not run**
under the user's lighter checkpoint rule. Seven default-off minimal/Zoo Wasm
hashes match the 409f0490 reference, which also matches the 363b49c2 receipt.
The explicit byte-identity waiver skips a new release perf run; the merge queue
retains its release gate. Default-off correctness uses the ordinary agent test
profile. Shipping Test262 and performance use frozen release-configured CLI/probes
(opt3 including dependencies/Jawsm, thin LTO, debug/assertions/overflow checks off).
An initial default-test thin-LTO build was stopped before tests because Cargo
also builds benchmark binaries; it is not a failed correctness result.

**Cold load improves; two seconds remains open.** Same dom-shim.js + base.js +
check workload, CPU 10, one compiler/Rayon thread, QUICK_UNITS=1, default FULL lazy
bootstrap, threshold 1000. Three fresh program caches per mode contain only the
matching shared runtime; this worktree's correctness jobs finish first. Every
process prints exactly `object,object,object,undefined`.

| Configuration | Median user instructions | Median seconds |
| --- | ---: | ---: |
| Previous 363b49c2 receipt, tiered (historical) | 34,484,453,956 | 3.670 |
| Class completion, tiered | **31,627,720,174** | **3.342** |
| Same-build eager control | 158,079,094,942 | 14.572 |

Instructions fall **8.284%** versus the earlier receipt and **79.992%** versus the
same-build eager control. The previous receipt comparison is not a concurrent
matched-binary series. Tiered times range 3.340–3.382 s, with close instruction
counts, so no noisy repeat is pooled. Process peaks are **334.9–361.5 MiB** tiered
and **747.0–749.3 MiB** eager. These include compiler/load state and temporary
memory. The tiered range overlaps the previous checkpoint; no incremental RSS
improvement or new exact steady guest-heap measurement is claimed.

**Latest actual-artifact census: zero base.js syntax fallbacks.** All **15,451
source functions interpret initially**, and **zero source functions compile
initially**. One source function tiers up, adding **3,792 native bytes** across
eight machine bodies. Only **one source function compiles through load**, versus
512 previously. Initial combined units have **9,591 machine bodies**, principally
native helpers; source functions and machine/helper bodies are separate counts.

| Native body bytes / remaining compiled code | Count | Bytes |
| --- | ---: | ---: |
| Base.js initially, including helpers/synthetic constructors | — | 2,516,589 |
| Base.js through load | 1 compiled source function | **2,520,381** |
| Combined units through load | — | 2,658,590 |
| Creation helpers | 7,625 | 752,512 |
| Expression helpers | 1,675 | 1,655,820 |
| Synthetic/implicit constructors | 250 | 109,328 |
| Remaining base source syntax blocker categories | **0** | **0** |

Base-attributed native body bytes fall **452,266 bytes (15.21%)** versus the prior
receipt. The **9,300 creation/expression helpers / 2,408,332 bytes** comprise
**90.72%** of initial combined native body bytes. These and implicit constructors
are the remaining native compilation census costs, supporting the load-costs
lane's helper work. No helper generation compression is implemented here. General
fallbacks still protect eval/with, field/static initializer-owned bodies,
non-standalone computed method names and duplicate initializer-bearing constructor
lowering; the existing arrow-super/instance-element syntax restriction remains.
None keeps a base.js source function native in this workload.

**Memory and representations.** Program grows **176 -> 184 bytes**; Function
remains 48 bytes and suspended frames 80 bytes. Headers stay 36 bytes and packed
source function records 33 bytes. The 506 base lexical contexts share one immutable
layout, encoded in a **3,073-byte** tail. The optional immutable map is shared by
linked Programs. Contexts are interned for a translation, then owned by Programs
and Store pins; the existing recent-program cache is bounded at 256 Programs.
Large encoded records retain the tail alongside decoded context metadata. There
is no new global cache, Function wrapper or per-private-read allocation. Private
operands avoid runtime name conversion; promotion emits nested shells in one
allocation and serialization writes directly into its existing output buffer.
Private name construction before interning, Scope/brand walks and semantic
argument/coercion allocations remain. Context cells materialize only when their
creation/island executes; derived constructors with islands conservatively use
six slots. Existing class retention assertions pass. Register limits stay 512 per
window and 65,536 roots overall; completed windows clear their roots.

Initial Wasm is **11,124,198 bytes**, including **9,984,036 data bytes**,
**8,107,079 header/bytecode bytes** and a **62,408-byte directory**. Logical owned
descriptor tables are **1,404,976 bytes** (excluding capacity, Script/source and
context-map storage); their actual cache wire is 986,853 bytes. Native text is
3,407,872 bytes and serialized image 16,073,464 bytes. The hot unit is 3,144 Wasm /
8,192 native-text / 21,656 serialized bytes. The fixed shared runtime is
**1,486,262 Wasm / 8,384,512 native-text / 12,018,288 serialized bytes**; its native
text grows 8 KiB versus the prior checkpoint. Serialized images overlap code/data
representations and must not be summed as independent resident allocations.

**Zoo instructions pass**, with three warmups, three samples and zero-iteration
setup subtraction. Every measured window has zero interpreter entries and zero
compilations.

| Zoo | Eager instructions | Tiered instructions | Change |
| --- | ---: | ---: | ---: |
| raytrace | 1,528,048,820 | 1,525,785,847 | -0.148% |
| richards | 1,249,044,792 | 1,304,106,909 | +4.408% |
| navier-stokes | 2,112,591,512 | 2,113,335,672 | +0.035% |
| deltablue | 1,442,937,586 | 1,478,597,197 | +2.471% |
| splay | 2,012,846,223 | 2,033,382,697 | +1.020% |
| crypto | 1,210,621,105 | 1,211,028,371 | +0.034% |

The [receipt](benchmarks/tier0-classes-complete-2026-11-05.json) retains all cold
and Zoo samples, passing-set/report hashes, known nonpassing paths, exact native
footprints, context metadata counts and default-off output hashes. Scratch/logs
stay in this worktree's target directory. Protected runners, adapters, gates and
aggregate ledgers are unchanged. The cold two-second target and full expanded
threshold matrix remain integration work.

## Phase 2: class-completion / load-cost merge continuation — 2026-11-05

Merge `e4ba2f43` incorporates integration `03b353d1` into this lane's `28334747`.
The immediate, unmodified combined cold measurement is **23,160,374,069 user
instructions / 2.533 s** for Full CLI and **19,978,710,814 / 2.153 s** for the
Bowser quick-host embedding total window. These are three-process medians on CPU
10, one compiler/Rayon thread, fresh program caches with only the shared runtime
seeded. The eager CLI control is 158,081,681,324 / 14.503 s. All outputs are
`object,object,object,undefined`; neither configuration meets two seconds.
Quick-host frontend/native windows are 8,440,037,662 / 6,460,981,801 instructions.
These are the requested before-continuation numbers, not an application run of
Bowser. Raw samples and logs stay under `target/load-costs3/` until the final
receipt is recorded.

The initial merge's infinity corpus exposed four optimized-script traps:
`arrow-super-call`, `class-constructor-locals`, `tier0-class-body-context` and
`tier0-class-context`. There are eight reported failures including uncleared
register windows after those native traps; 676 cases execute. Contextual creators
now use the incoming derived-closure opcode, which requires an ordinary code
index. The older sharing pass could instead give it a tagged site-record address
when the helper happened not to read its fourth parameter. Sharing must exclude
`derived_context`, and field-initializer hooks also require ordinary code indices.
This is a merge integration defect, not a pre-existing passing-set failure.
The targeted four scripts pass all eight compiler-variant cases at infinity
with the contextual guard (1,756 entries, zero compilations). Full light gates
will be rerun on the corrected final source; no passing merge checkpoint is
claimed from the failed corpus.

The next measured-weight experiment is bulk creation of ordinary named class
methods from immutable records, preserving declaration helpers' fourth Scope
argument and every per-evaluation Function. The prior actual unit contains
6,468 matching method sequences. Implicit constructor auditing also finds two
code shapes after ignoring encoder-generated control-label names (222 derived,
28 base). Any constructor sharing will require exact compiler-body equality,
with separate constructor objects and source descriptors; this audit alone is
not a production optimization or a measured latency saving.

### Third-session implementation, measured costs and final light gates

Production source `229d914d` includes ABI guard `e7294955`, method recipes
`a5f77d67` and exact implicit-constructor sharing. Merging integration again before
this checkpoint reports already up to date at `03b353d1`. Tiering stays opt-in.
The replacement path retains the class-binding helper's initialization Scope;
it does not borrow that fourth argument for a record. Runtime method creation
calls the same factories in source order, preserving Function/source/prototype/
home-object identity and mutable captures. Only exact named-method sequences
match; computed names, accessors and other shapes retain native fallback.
Constructor buckets use streamed fingerprints plus full structural equality,
including collision fallback; no second textual body representation is retained.

| Cold load, three processes on CPU 10 | Median instructions | Median seconds |
| --- | ---: | ---: |
| Immediate combined merge, Full CLI | 23,160,374,069 | 2.533 |
| Corrected recipes/constructors, Full CLI | **21,347,612,585** | **2.336** |
| Immediate combined merge, Bowser quick-host window | 19,978,710,814 | 2.153 |
| Corrected recipes/constructors, Bowser quick-host window | **18,429,504,457** | **2.033** |
| Final same-build eager CLI control | 158,077,578,727 | 14.465 |

The final bundle uses 7.83% / 7.75% fewer instructions than the immediate merge;
it includes the necessary ABI guard as well as the two optimizations. Neither
median meets two seconds. The quick-host numbers follow Bowser's configuration,
not a Bowser application run. All load outputs match the check marker. Code and
seconds are not attributed separately to the two optimizations. The final
full embedding total is 21,307,910,176 / 2.277 s; the CLI includes additional
cache/publication and host work outside that embedding window.

| Disjoint Full embedding component | Instructions |
| --- | ---: |
| Boa syntax | 3,014,557,251 |
| Boa scope analysis | 441,947,132 |
| Oxc parse/scopes/bytecode catalog | 956,834,414 |
| Other Rust frontend | 3,973,913,213 |
| Initial Full Wasmtime compile | 6,393,902,921 |
| First-use RegExp engine compilation | 2,391,891,328 |
| First-use Intl engine compilation | 3,843,720,972 |
| Execute residual after those engine compile windows | 227,750,165 |
| Runtime/engine creation and cached runtime loading | 57,458,721 |
| Unit instantiation | 4,359,171 |

The frontend totals 8,387,252,010 instructions. Its nested body passes cost
1,394,524,624, native lowering 576,043,759 and sharing/recipes 210,328,994; do not
add those nested rows again. The execute residual includes engine native-cache
publication, engine instantiation, one tier-up and JavaScript load work, not only
application execution. Independent medians leave a small host/measurement
remainder. Quick initial compilation falls from 6,460,981,801 to 4,964,656,252
instructions (23.16%). The Boa total remains **3,456,504,383**: full syntax and
scopes still feed early errors, native island lowering, capture/Scope layouts,
canonical name ordering and source descriptors. Oxc already duplicates much of
that work. Removing Boa requires replacing all those contracts and parsing
remaining native ranges with their lexical/private context; emptying interpreted
bodies would lose validation and captures. No unsafe parse/scope skipping is
introduced in this checkpoint.

**Fixed engines are not Wasmtime Engine creation.** The **6,235,612,300** Full
instructions are `Module::new` compilation of the fixed RegExp and Intl Wasm
modules on first use. `Engine::new` plus cached runtime loading is in the much
smaller runtime row. `src/engines.rs::module` caches compiled modules per Wasmtime
Engine identity (at most four identities), and `cached_engine_module` maps a
compatible private native artifact before compiling. New page Stores instantiate
separate engine memories/instances and slots; they do not inherently compile
engine code again. Thus a shared-Engine Bowser host pays this on the first native
cache miss, not once per page; compatible disk hits can avoid it even in later
processes. Engine identities, configuration, build compatibility, cache availability
and eviction delimit that guarantee. Bowser itself was not inspected or changed.
The cold gate still includes these first-use compiles; no prewarming/provisioning
cost has been silently removed. Explicit native-asset provisioning could move
this fixed work to install/startup, but must report its work and artifacts there.

The final Full initial unit has **2,224 defined bodies / 1,354,941 native body
bytes**, plus the hot unit's **eight / 3,792**. Base.js has **15,451 initially
interpreted source functions**, zero initially native source functions and one
source tier-up: **one compiled source function through load**. Inclusive
base-attributed body bytes through load are **1,314,539**. Source counts and
helper/machine counts are distinct. Combined units' native body bytes through load fall
25.08% versus the immediate merge. Restoring contextual creators raises machine
body count; that guard is required for correctness.

| Remaining native code / metadata | Count | Full native bytes |
| --- | ---: | ---: |
| Function creation helpers | 507 | 83,116 |
| Class-binding declaration islands | 1,095 | 854,249 |
| Class assignment islands | 91 | 49,316 |
| Class expression islands | 13 | 4,831 |
| Native for-in islands | 64 | 257,164 |
| RegExp islands | 242 | 32,835 |
| Suspending creation islands | 151 | 17,244 |
| Object methods/accessors | 16 | 10,284 |
| Template objects | 3 | 1,143 |
| Synthetic constructors | **2 (was 250)** | **662 (was 109,328)** |

All native islands together occupy 1,227,066 bytes. The **1,199 class islands /
908,396 bytes** remain the largest code group; compact method runs reduce their
size without eliminating their per-site class setup. Whole-class recipes with a
separate record operand and the original Scope contract are a supported next
investigation; no broader Scope/fallback-granularity rewrite is made here.
Outlining encodes **6,468 named-method creation sequences as 1,070 run records**,
using **81,896 immutable data bytes**; repeated evaluations still create fresh methods. Existing creation sharing removes 7,118 bodies with 7,120 records /
85,440 data bytes. No frame/argument wrapper, host crossing or persistent GC root
is added per method run. Captured Scope cells and the actual Function objects
remain necessary allocations. Compiler-local name vectors, fingerprint buckets,
reference replacements and rewritten IR buffers die after compilation; temporary
native helper IR/body passes and conservatively reserved helper-buffer capacity
remain frontend costs.

**Memory accounting.** Initial unit Wasm is **10,628,626 bytes**, including
325,400 code and **10,151,372 data bytes**. Header/bytecode and directory remain
8,107,079 / 62,408 bytes. Relative to the immediate merge, code loses 134,492
bytes and data gains 75,848; total Wasm falls 47,546. Full native text is
1,626,112 and serialized image 12,851,344 bytes; hot text/image add 8,192 / 21,656.
The fixed runtime is 1,486,480 Wasm / 8,384,512 native-text / 12,018,544 serialized
bytes: +218 Wasm, +641 native body bytes, **unchanged text segment size**, and
+256 serialized versus the merge. RegExp/Intl text remains 593,920 / 888,832 and
serialized 833,928 / 1,141,296. These representations overlap and are not additive
resident memory. Method records also occupy their unit's linear data copy.
Program/Function layouts and register limits are unchanged; the new translator
Vec is compile-local, collected only for initial positive-tier units.

Cold tiered process peaks are **351.4–366.6 MiB**, versus immediate-merge
350.3–359.9 MiB and same-build eager 738.0–750.4 MiB. Native-code savings do **not**
establish an incremental RSS improvement: no improvement is measured here.
These are mixed compile/load peaks, not steady guest-heap measurements. Eager Boa,
native lowering/body passes, encoded data/copies and allocator capacity remain.

The full linked corpus passes **680/680** cases in both compiler variants at
infinity and 2. Infinity has **4,806,328 entries / zero compilations**; threshold 2
has **6,667 / 3,143**, with empty register windows after every script. New exact
stdout fixtures cover Scope initialization, captures and healing, reentry, method
order, static targets, constructor identity/source/new.target/heritage and private
initialization. Both ordinary whole-module variants pass the four new cases.
The development method selection passes 627/627 unoptimized Test262 variants.
The expanded selection now covers **9,964 files / 19,365 variants**. Shipping off,
shipping threshold 2 and unoptimized threshold 2 each pass **19,337**, with the
**identical passing set**, 24 runtime failures and four unsupported variants.
Passing-set SHA-256 is
`629decbdcf4ef144c113ad7c6fd701575f190f6e1554a7da010dfd3bac13e6ae`.
The 14 nonpassing paths are exactly the class-completion receipt's known paths;
no additional nonpassing path is introduced. Both shipping reports are recorded
with test262-progress.py against frozen source `229d914d`; the unoptimized report
is diagnostic. Both new fixtures also pass at threshold **0** (four cases,
zero interpreter entries / compilations). No full library or integration rerun
is claimed under the lighter rule.

All seven default-off minimal/Zoo Wasm hashes match the gated integration receipt,
so the user byte-identity waiver skips a fresh release perf gate. Six warmed Zoo
instruction comparisons pass, with zero measured-window interpreter entries and
compilations: RayTrace -0.1483%, Richards +4.4081%, Navier-Stokes +0.0350%, DeltaBlue
+2.4714%, Splay +1.0210%, Crypto +0.0481%. The fixed 5% instruction budget is kept.
The full expanded off/0/infinity/2 Test262 matrix and stratified samples remain
deferred under the user's lighter checkpoint rule.


The two-Store engine check executes RegExp and Intl in two page Stores of one
Engine, retaining both Stores: **four loads / two compilations**. The first loads
compile; second module-cache lookups take 201 ns / 80 ns and instantiate separately
(60.1 / 23.4 microseconds in that diagnostic). These times explain cache lifetime,
not the cold gate. Quick-host compile windows measure 2,141,613,824 RegExp plus
2,579,880,698 Intl instructions: **4,721,494,522** with no fuel/no inlining, versus
6,235,612,300 for Full CLI. Its execute residual is 293,689,201 instructions.
Thus the quoted 6.24 G belongs to the Full engine configuration, not an invariant
across host settings. No Bowser file or cache policy is changed.

A separate counter module enters **all 1,199 class islands / 908,396 native bytes**
at load, with 1,212 total class-island invocations. Across all islands, 1,377 bodies
enter 1,403 times. The 298 never-entered islands occupy **293,405 native bytes**
(23.91% of island bytes), chiefly **63 for-in helpers / 254,218 bytes**. First-use
deferral still cannot avoid the dominant class work. Further whole-class recipes
and faithful Oxc metadata remain the supported per-page investigations; engine
native-asset provisioning concerns the separate first-cache-miss cost. The
counter run's uninstrumented unit is byte-identical to the actual census unit;
instrumented code supplies invocation counts only, not size/instruction/time
claims. Counter storage remains bounded by island count and dies with its Store.

Actual Bowser-configured initial native bodies are **1,524,519 bytes**; its Full
hot Wasm recompilation with no fuel/epochs/no inlining adds **3,950**, totaling
**1,528,469 bytes**. As before, that hot figure is a recompile of the CLI load's
actual hot Wasm because the probe support host does not publish promotions.

The [checkpoint receipt](benchmarks/tier0-load-costs-recipes-2026-11-05.json)
retains raw repeats, phase windows, fixed assets, native/source census, exact
passing hashes, known failures, default-off hashes, Zoo samples and the engine
cache/counter checks. All scratch/logs stay under `target/load-costs3/`. Final
integration merge is already up to date at `03b353d1`; agents.py and diff checks
pass. No protected runner, adapter, gate or aggregate ledger changes. This is the
short-session checkpoint boundary: tiering stays opt-in, the two-second cold
medians remain above target, and the full threshold matrix/samples are deferred
under the lighter checkpoint rule.

## Phase 2: shared-runtime cache definition and fourth-session continuation

The user explicitly defines the cold gate as **cold cache except the shared
runtime**, including fixed lazy engines in that shared runtime. Before changing
production source at `ff59be86`, the harness warms RegExp, Intl, Temporal and
normalizer using a small independent script, then copies only `runtime-*`
Wasm/manifests/native artifacts into a fresh private cache per sample. No page
source, unit Wasm/native, lazy descriptors or program artifact is copied. The
page still runs from source through the load-end marker; cache warmth concerns
native shared assets, not OS page-cache eviction. Existing harness defaults keep
the previous runtime-only seed. The fixed native assets retain their build and
Wasmtime-configuration compatibility rules; their one-time compilation occurs
in the untimed preparation step, rather than being claimed as eliminated work.

| Three-process median, CPU 10, one compiler thread | Engines cold (prior receipt) | Shared runtime including engines |
| --- | ---: | ---: |
| Actual Full CLI, instructions / seconds | 21.348 G / 2.336 | **15.111 G / 1.836** |
| Full embedding total, instructions / seconds | 21.308 G / 2.277 | **15.073 G / 1.720** |
| Bowser quick-host probe total, instructions / seconds | 18.430 G / 2.033 | **13.708 G / 1.614** |

**The two-second load gate passes under the user's shared-runtime definition**
for both the actual Full CLI and the Bowser-configuration probe. This is not a
Bowser application measurement. The engines-cold comparison remains above two
seconds. All samples produce `object,object,object,undefined`. Measurements are
serial on CPU 10; an initial overlapping same-CPU diagnostic is explicitly
excluded from wall-time claims. Instructions remain the primary cost evidence.

| Disjoint embedding component | Full instructions | Quick instructions |
| --- | ---: | ---: |
| Boa syntax | 3,015,338,596 | 3,014,682,714 |
| Boa scope analysis | 442,313,430 | 442,013,765 |
| Oxc parse/scopes/bytecode catalog | 956,778,299 | 956,833,162 |
| Other Rust frontend (by subtraction) | 3,975,218,886 | 3,975,244,503 |
| Initial Wasmtime native compile | 6,393,760,236 | 4,964,603,529 |
| RegExp / Intl engine compilation | **0 / 0** | **0 / 0** |
| Execute, including engine mapping/instantiation and one tier-up | 230,447,070 | 294,955,352 |
| Engine creation and cached runtime loading | 57,471,263 | 57,469,189 |
| Unit instantiation | 4,360,634 | 4,353,585 |

The frontend totals 8,389,649,211 / 8,388,774,144 instructions. These are
independent phase medians; small host/measurement remainders are not application
execution. Native/source census is unchanged because these runs use the exact
previous binary: all **15,451 base.js source functions start interpreted**, zero
initially native; **one source tier-up**, **1 compiled source function through
load**. Full combined initial/hot native bodies remain **1,358,733 bytes**;
quick initial plus no-fuel Full hot bodies remain **1,528,469**. Class islands
still number **1,199 / 908,396 Full native bytes**, and all enter during load.
Other leading costs remain 64 native for-in islands / 257,164 bytes and 507
creation helpers / 83,116 bytes. The new cache definition does not reduce these
per-page compilation costs or the 3.458 G Boa syntax/scope work.

The [shared-runtime measurement receipt](benchmarks/tier0-load-costs-shared-runtime-2026-11-05.json)
retains all accepted repeats, the side-by-side previous measurements, seeded
artifact names and unchanged native census. Scratch is `target/load-costs4/`.
The next experiment shares whole class-setup shapes using a fifth explicit
record argument and small per-site tail-call thunks, preserving all four
original frame arguments. Boa parse deferral must retain early errors, capture
and canonical-name summaries, native-island lexical context and accurate source
ranges; a wholesale empty-body substitution is still unsafe.

### Fourth-session class recipes: native code, costs and checkpoint gates

Production source `75c4f50e` incorporates integration `abb72232` through merge
`f20f5297`. That merge brings the native hoisting/array-elision corrections and
three exact-output fixtures. The earlier isolated class measurements use
`b58496f2` before this merge; the final measurements and correctness runs use
the merged source. Tiering remains opt-in; positive-tier cache identity is
`v39`. Scope storage and island selection/granularity are unchanged.

**Sharing must survive the native compiler.** The first direct-tail-call recipe
experiment (`4ae1fa91`) shrinks portable Wasm but Full Wasmtime inlines the
recipe back into each site. Full native bodies grow **10,374 bytes**, and Full
embedding instructions rise from 15.073 G to 15.153 G. This experiment is rejected;
its superseded correctness jobs are not claimed as passing checkpoint gates.
The replacement uses a private typed function-reference global per shared shape
and `return_call_ref`. Each thunk passes the original Scope, this, arguments
and metadata, followed by a separate i32 record address. The fourth argument
remains the declaration's initialization Scope. No global record pointer or
JavaScript wrapper is used; reentry cannot replace an outer call's record.

Only complete equal setup shapes share code, with varying i32 constants stored
per site. Named locals and their allocation counters are retained; already
resolved numeric-local bodies stay native because an extra parameter would shift
their slots. Branches/loops/EH, unknown raw text, contextual islands, NaN payloads
and late named-property-cache operations retain the original native path. Native
calls and property definitions retain source order, and all constructors,
prototypes and methods remain fresh per evaluation. Source descriptors, mutable
captures and property ordering are preserved. Both the shared recipes and the
site thunks count in the footprint below.

| Full native class setup | Bodies/sites | Native body bytes |
| --- | ---: | ---: |
| Previous class islands | 1,199 | 908,396 |
| Remaining general class bodies | 965 | 813,515 |
| Site thunks | 234 | 20,592 |
| Shared recipes | 10 | 5,001 |
| **New class setup total** | 1,199 sites + 10 shared bodies | **839,108** |

Class setup saves **69,288 bytes (7.63%)**. The selected 234 sites previously
occupied 94,881 bytes; their thunks and shared bodies now occupy 25,593. All class
sites still execute native setup at load; no lazy first-use avoidance is claimed.
Combined initial units have **2,234 machine bodies / 1,285,653 native body bytes**;
the hot unit adds **eight / 3,792**, for **1,289,445 bytes through load**, down
5.10% from 1,358,733. Machine/helper counts differ from source-function counts:
all **15,451 base.js source functions start interpreted**, zero start native,
and **one source function tiers up** through load. There are still zero base.js
source-syntax fallback categories.

The remaining leading census costs are the 965 general class bodies / 813,515
bytes, 64 native for-in islands / 257,164, 507 creation helpers / 83,116, 242 RegExp
islands / 32,835, 151 suspending-creation islands / 17,244 and 16 object
method/accessor islands / 10,284. The two shared synthetic constructors remain
662 bytes. Class thunks/recipes account for another 25,593 bytes. The earlier
entry census showed all 1,199 class sites execute, whereas 63 of 64 for-in bodies
were never entered at load; that remains evidence for future work, not a new
island-deferral implementation.

| Shared-runtime source-cold embedding phases, final source | Full instructions | Quick instructions |
| --- | ---: | ---: |
| Boa syntax | 3,014,841,184 | 3,015,228,875 |
| Boa scopes | 442,132,374 | 442,527,483 |
| Oxc parse/scopes/bytecode catalog | 956,909,473 | 956,908,620 |
| Other Rust frontend, by subtraction | 4,015,179,054 | 4,013,073,118 |
| Initial native compilation | 6,096,363,542 | 4,790,718,745 |
| Execute, including fixed-engine mapping/instantiation and one tier-up | 230,138,600 | 294,606,139 |
| Runtime/Engine creation and cached runtime loading | 57,466,831 | 57,471,587 |
| Unit instantiation | 4,364,421 | 4,431,831 |
| **Total window** | **14,816,771,284** | **13,573,653,614** |

Frontend totals are 8,429,062,085 / 8,427,738,096. Independent phase medians leave
small host/control remainders. Full native compilation falls 297.397 M
instructions (4.65%); quick falls 173.885 M (3.50%). The Full sharing/recipe phase
rises from 208.725 M to 261.816 M; source-wide shape matching is not free. The net
embedding savings are **1.70% Full / 0.98% quick** versus the shared-runtime
baseline. Boa syntax/scopes remain **3,456,973,558 Full instructions**: **lazy Boa
parsing is not implemented**. Its early-error, capture, canonical-name and native
range/context contracts and the staged source-summary design are recorded in
[tier0-load-costs.md](tier0-load-costs.md). This is the short-session checkpoint
boundary for that remaining architectural work, not a claim to have removed Boa.

**Memory and representations.** Initial Wasm is **10,616,747 bytes**, including
**307,407 code / 10,155,856 data bytes**, versus 10,628,626 / 325,400 / 10,151,372.
The 234 records add **4,484 immutable data bytes**, also copied into unit linear
memory. Header/bytecode and directory remain 8,107,079 / 62,408 bytes. The emitted
unit link reserves **163 linear-memory pages before and after** (10,682,368
bytes); this checks capacity rather than treating the record byte count as an
extra page allocation. It is an initial reservation, not a post-load heap reading.
Full native text falls **73,728 bytes**, to **1,552,384**; hot text adds 8,192.
Initial serialized native image falls 108,920 bytes to **12,742,424**; hot adds
21,656. Quick initial native bodies are **1,467,146**, plus **3,950** for the actual
hot Wasm recompiled Full without fuel/with epochs/no inlining: **1,471,096**.
That hot-code provenance matches the previous receipt; the probe is not Bowser.

Ten unit-local typed code references add **160 bytes of VMGlobalDefinition
values** and **320 bytes of VMFuncRef definitions** on this 64-bit layout, plus
signature/relocation/allocator metadata not separately measured. They refer to
code and live with their unit/Store, without new JS Function/Scope/frame layouts
or per-class JS allocation. Shape keys, grouping/constant vectors, copied local
metadata and rewritten IR die during compilation. Records and code remain for
the unit lifetime, including after factory tier-up. Serialized data/code/images
overlap and are not independent resident allocations. No incremental peak-RSS
or steady guest-heap improvement is claimed; eager Boa and retained compiler
capacity remain. No new process-wide cache, queue or completed-request root is
introduced.

**Correctness and steady execution.** The linked corpus passes **688/688** cases
in both compiler variants at infinity and 2. Infinity has **4,806,648 entries /
zero compilations**; threshold 2 has **6,743 / 3,181**, with empty register windows
after every script. The exact-output fixture covers captures, fresh identity,
derived/native fallback, method order, reentry, per-site class/method sources,
old closures after factory/method promotion and the two actual shared anonymous
class sites (two thunks / 16 record bytes in the diagnostic). Shipping off and 2
each pass **19,337 / 19,365** variants across **9,964 files** with the identical
passing set and the same 24 runtime failures / four unsupported variants. The
passing-set hash remains
`629decbdcf4ef144c113ad7c6fd701575f190f6e1554a7da010dfd3bac13e6ae`.
The unoptimized method selection passes **627/627**. Shipping measurements are
recorded in new files with test262-progress.py against `75c4f50e`.

All seven default-off minimal/Zoo Wasm artifacts remain byte-identical to the
integration receipts, so the user's waiver skips a fresh release perf gate.
The separate warmed Zoo instruction gate passes with three warmups, three
samples, setup subtraction, zero timed interpreter entries and zero timed
compilations: RayTrace -0.1477%, Richards **+4.4084%**, Navier-Stokes +0.0352%,
DeltaBlue +2.4713%, Splay +1.0203%, Crypto +0.0288%. The full expanded
shipping off/0/infinity/2 matrix and stratified samples remain deferred under
the user's lighter checkpoint rule.

**Final load-end gate: passes with shared runtime/engines.** After all worktree
builds and tests finish, three alternating fresh processes per Full CLI are
pinned to CPU 10 with one compiler/Rayon thread, followed by three serial quick
probe processes. Every process receives a fresh program cache containing only
its binary/configuration's warmed shared-runtime and fixed-engine artifacts.
All outputs match the load-end marker.

| Final post-gate source-cold median | Instructions | Seconds |
| --- | ---: | ---: |
| Alternating baseline `ff59be86`, Full CLI | 15,114,242,861 | 1.836 |
| Candidate `75c4f50e`, Full CLI | **14,859,555,459** | **1.820** |
| Candidate quick-host embedding total | **13,574,038,004** | **1.620** |

The initial cache-definition measurement was 15.111 G / 1.836 s CLI and
13.708 G / 1.614 s quick; the engine-cold historical controls remain 21.348 G /
2.336 s and 18.430 G / 2.033 s. The final Full CLI instruction reduction versus
the alternating baseline is 1.69%. The small wall-time difference is not an
isolated latency claim for class sharing. Earlier final-source measurements
concurrent with gates had medians **2.472 s CLI / 2.026 s quick**, despite
essentially identical instructions. They remain in the receipt as noisy samples;
the serial post-gate repeats establish the reported wall-time medians. This is
source/program-code-cache cold, not OS page-cache eviction or a Bowser app run.
Fixed-engine compilation remains untimed shared-asset preparation, not eliminated
work. No engine-cold final-source latency improvement is inferred.

The new fixture also passes threshold 0 in both compiler variants (two cases,
zero interpreter entries/compilations). The selected ordinary whole-module gate
passes **8/8 cases across four fixtures** in default and unoptimized modes,
including all three incoming native fixes. Cargo finished its selected integration
target before a planned direct-CLI substitution, so these are actual
`js_regressions` results. No substitute run is claimed. The native target's Cargo
build also compiled package binaries and took 22m26s; this is test/build overhead,
not load timing. `agents.py check --path .`, Python syntax compilation and
`git diff --check` pass. No protected runner, adapter, gate or aggregate ledger
changes are made.

The [final code-root receipt](benchmarks/tier0-load-costs-code-roots-2026-11-05.json)
retains accepted and noisy repeats, the rejected inlining experiment, disjoint
phase windows, native/class/linear-capacity footprints, passing-set hashes,
known failures, corpus counters, default-off hashes and Zoo samples. Scratch
stays under `target/load-costs4/`. This checkpoint completes the cache-definition
measurement and guarded class-code sharing; source-range Boa parsing remains
explicitly unfinished for the next session.

Post-gate Full CLI peak RSS ranges are **349.2–362.3 MiB candidate** and
**349.3–365.2 MiB alternating baseline**. The overlapping mixed compile/load
peaks do not establish an incremental resident-memory improvement.


## Phase 1 full threshold-matrix validation (2026-11-05 UTC)

This lane tests production source `df7abc8aa55b3384300956fdae6a6dcf0622b202`
on `agent/tier0-matrix`. It changes only documentation and measurement data:
there are **no compiler/runtime changes and no tiering-specific fixes**. Commits
`278f5089` and `fda51b3b` preserve the initial shipping passing sets; the final
receipt adds the unoptimized selection, fresh threshold-2 repeat and gates.
Tiering remains opt-in.

Every full run selects **47,792 core/Annex B files / 91,698 variants** from the
pinned inventory. Shipping runs use `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` through
`scripts/agent-test262.sh`. This is the expanded full selection, beyond the
previous 9,964-file checkpoint. Off is the shipping baseline. “Before → after”
records the unchanged result because no implementation fix was needed; shipping
2 additionally has an independent final full repeat with **zero reused results**.

| Threshold / compiler configuration | Passing before → after | Lost from shipping off, before → after | Gained over shipping off, before → after |
| --- | ---: | ---: | ---: |
| Off / shipping | 91,595 → 91,595 | 0 → 0 | 0 → 0 |
| 0 / shipping | 91,595 → 91,595 | 0 → 0 | 0 → 0 |
| Infinity / shipping | 91,595 → 91,595 | 0 → 0 | 0 → 0 |
| 2 / shipping | 91,595 → 91,595 | 0 → 0 | 0 → 0 |
| 2 / unoptimized | 91,578 → 91,578 | 17 → 17 | 0 → 0 |

All shipping passing sets, including the fresh repeat, have SHA-256
`eefe16eeeb7729a38c0542a79b5f6b1908a2d995e7d6eebda897fdacd3f7cced`.
The shipping passing-set gate therefore has **zero losses and zero gains** at
all thresholds. Their 103 shared non-passing variants comprise 87 runtime
failures, four runtime crashes, eight unsupported compiler variants and four
timeouts. Complete members, error messages and ranked signatures are archived;
these failures also reproduce in a 57-file / 103-variant tiering-off selection.

**Unoptimized differences, most variants first.** Comparing shipping off with
unoptimized 2 changes both tier policy and compiler configuration. A separate
unoptimized, tiering-off run of all 13 affected files / 26 variants reproduces
all **17** additional failures with identical status, phase, error type, message
and stdout (the nine other variants pass):

- **13 variants:** borrowed Array methods operating on `arguments`, across
  `every`, `filter`, `map`, `reduce`, `reduceRight` and `some`. Assertions include
  a callback count or result length of two instead of three, an absent third
  result, and false reduction results.
- **Four variants:** string-content assertions, two each in legacy
  `String.prototype.anchor` and JSON ASCII escaping. The recorded messages show
  corrupted UTF-16 `name` contents, including `\u0006\u0000` in place of `me`.

These remain native unoptimized compiler-configuration failures at this source;
they are **not failures introduced by threshold 2**. No cause specific to tiering
needed a fix, so no new `tests/js` fixture or implementation commit was added.
The [reproduction instructions](benchmarks/tier0-matrix-2026-11-05/README.md),
[additional-failure paths](benchmarks/tier0-matrix-2026-11-05/2-unoptimized-loss-paths.txt)
and [native comparison proof](benchmarks/tier0-matrix-2026-11-05/unoptimized-off-delta-proof.json)
retain exact reproductions and all matching outcomes.

**Execution and provenance.** Shipping 2 resumes 46,900 authenticated variants
from eight to 24 workers after the other modes finish. Unoptimized 2 resumes
13,150 variants from eight to 16 workers. The wrapper's supported
`--reuse-results` path verifies the frozen executable, runner, adapter, bootstrap,
pin, harness, selected sources and checkpoint prefix. Compiler options and the
90-second timeout are unchanged. Interrupted partial reports are not counted as
separate full selections. The final shipping-2 run starts afresh on 16 workers,
executes all 91,698 variants without result reuse and matches off again.

Each full passing set is saved as a compressed, sorted JSON array of
`[path, mode, engine]` triples under
[the artifact directory](benchmarks/tier0-matrix-2026-11-05/README.md).
Per-run metadata records report, results, selection and passing-set hashes.
Shipping measurements are recorded with `scripts/test262-progress.py record`;
unoptimized results are kept in the receipt rather than recorded as shipping
measurements. Scratch, reports, frozen binaries and caches stay under this
worktree's `target/tier0-matrix/` and `target/test262-agent/`, apart from the
wrapper-managed shared infrastructure. Completed Rust incremental files were
removed from this worktree to release roughly 3 GiB of shared disk space;
measured artifacts are retained.

**Linked JS corpus:** `scripts/agent-cargo.sh test --lib -- tier0_js_corpus
--ignored --nocapture`, with the threshold set per run, passes both compiler
configurations. Infinity passes **688/688** cases, with **4,806,648 interpreter
entries / zero compilations**; threshold 2 passes **688/688**, with **6,743 entries /
3,181 compilations**. Every script leaves an empty register window. These are
linked-unit executions that exercise the interpreter, not ordinary whole-module
regressions with an ineffective threshold environment variable.

**Default-off bytes:** fresh compiles of the minimal program and all six Zoo
programs match both the integration receipt and this lane's initial artifacts,
**seven out of seven byte-identical**. The minimal program remains **969,127
bytes**. No ordinary off-mode emitted-code or output-size change is introduced.

**Tiering-on Zoo instruction gate:** the release-settings `tier0_steady` probe
runs on reserved CPU 2 with three warmups, three samples and setup subtraction.
Every timed sample has **zero interpreter entries and zero compilations**.

| Workload | Threshold-2 instruction change versus eager |
| --- | ---: |
| RayTrace | -0.1481% |
| Richards | **+4.4083%** |
| Navier-Stokes | +0.0352% |
| DeltaBlue | +2.4713% |
| Splay | +1.0204% |
| Crypto | +0.0300% |

The worst change remains within the **5%** instruction budget. This lane adds no
runtime allocations, copies, conversions, caches or roots. No RSS, guest-heap or
compile-CPU improvement is claimed. Existing eager Boa parsing, native islands
and tier-up compilation costs remain as described above.

The [consolidated receipt](benchmarks/tier0-matrix-2026-11-05.json) contains the
matrix, native failure groups, complete Zoo samples, corpus counters, byte hashes
and reproduction commands. `scripts/agents.py check --path .` and whitespace
checks pass. No protected runner, adapter, gate, agent script or aggregate
campaign/progress file changes are made. This closes the deferred full shipping
threshold matrix; it does not implement lazy Boa parsing or change the opt-in
policy.

## No-native preparation lane: setup-data checkpoint (2026-11-05)

The first no-native checkpoint interprets 8,881 borrowed-frame setup helpers as
732,724 data bytes and routes ordinary for-in through its existing bytecode
emitter. Frozen release `1d7f7fe6` reduces initial combined native bodies
**1,285,222 → 252,757 bytes**, functions **2,233 → 390**. Source-cold/shared-runtime
instruction medians fall **14.763 → 9.589 G Full** and **13.508 → 9.465 G quick**.
QuickJS-NG compile-only for the same shim/base/marker source is **1.563 G / 0.139 s**.
This is a partial checkpoint: roughly 8 G frontend instructions remain, Boa is
unchanged, field hooks and several helper categories stay native, and data-only
units are not implemented. Actual-small-script Ferroscript/API phase measurements
remain open; the independent replay here uses shim, base and a synthetic inline.

Both linked JS corpus thresholds pass 694/694 cases; shipping off/2 preserve the
same 19,385/19,413 selected Test262 passing set; embedding/background tests and the
separate Zoo instruction gate pass (worst +4.4081%). Seven default-off portable
outputs remain byte-identical. Compiler-only audit follow-ups through `4806c382`
retain exactly the measured page Wasm, with separately documented focused checks
and a 23.6% reduction in the setup/outlining compiler phase in its diagnostic
profile. See [the lane report](tier0-no-native.md) and its
[receipt](benchmarks/tier0-no-native-2026-11-05.json) for provenance, noisy wall-time
repeats, memory accounting, remaining native census and next-checkpoint work.


## No-native preparation lane: shared script entry checkpoint (2026-11-05)

The third no-native checkpoint, production `9978ede3` after merging integration
`222b563b`, encodes the remaining measured class/object/template islands as guarded
data and uses a source-independent script-record entry Module for ten of eleven
YouTube corpus scripts. The Module cache is bounded to eight Engine/configuration
entries and retains no source or Store roots. Completion lives in the private
recipe window; strictness, exception and same-instance reentrancy tests pass.
Initial combined native code is only init/run: **two carriers, 1,348 Full / 1,713
quick body bytes, 289 Wasm code bytes**, versus twelve functions and 13,402 /
16,286 body bytes at the combined starting head. Final native text is 8 KiB.

Source-cold/shared-runtime load is **4.902G / 0.712 s Full** and **4.955G / 0.728 s
quick**, versus starting paired **4.985G / 0.734 s** and **5.024G / 0.732 s**.
QuickJS-NG compile-only for the combined control is **1.563G / 0.135 s**. All eleven
independent sources reduce instructions against the starting head. DOM shim is
**89.526M → 69.390M Full**, versus **2.461M** QuickJS; base is **5.658G → 5.531G**,
versus **1.588G** QuickJS. Per-phase and per-script instruction/time tables,
retained-memory accounting and protocol limitations are in
[the lane report](tier0-no-native.md) and
[receipt](benchmarks/tier0-no-native3-2026-11-05.json).

The final corpus passes **726/726** at infinity and 2 in both configurations;
infinity CHECK_ENCODE bytes match. Targeted shipping Test262 off/2 have the exact
same **24,275/24,307** passing set and identical nonpassing outcomes. Embedding,
background, independent, linked and eval checks pass. Seven default-off outputs
are byte-identical; Zoo instructions stay within 5% (worst Richards +4.409%).

This is a partial preparation checkpoint. Setup still follows native lowering and
binding analysis; moving it earlier must reuse lazy-parse's direct oxc catalog and
binding plan. About 4.600G frontend instructions remain, including Boa and native
passes. The oxc-only/QuickJS preparation goal is not achieved. Baseline body
filtering reduces fresh-thread reconstruction **45.039M → 34.145M** instructions;
whole-process RSS samples do not establish lower resident memory.
