# Slot-resolved lexical bindings

Lane: bindings-lexical. Goal: no name-keyed lookups for bindings the
compiler can resolve statically.

The translator keeps every binding in a runtime `Scope` (a parent pointer and
a dense array of (metadata, value) pairs) and names it by its interned key:
`get_variable`, `assign_variable`, `declare_variable`, `fs_resolve_binding`
and friends walk the scope chain and scan each environment's entries
(`variablemap_get`). The binding optimizer (`src/bindings.rs`) replaced this
for functions with a single environment: their bindings became Wasm locals,
or fixed slots of one environment created at entry. Every other function kept
the name-keyed path for all its bindings, and so did its closures' references
to them, however deep. Any of these made a function fall back:

- a `try`, a block, loop, `switch` or catch environment, a class or
  function-name scope, or a parameter list with expressions;
- a scope operation the pass did not recognize: private names
  (`fs_private_environment_at`), self tail calls passing `$parentScope`,
  `delete`, mapped arguments, and the snapshot locals of named function
  expressions and class scopes;

and the second group also made the function *opaque*, which propagated to
every enclosing function: one named function expression or class with
private fields put a whole bundle's wrapper on the name-keyed path.

## Measurement

`src/binding_report.rs` counts what is left. `FERROSCRIPT_BINDING_REPORT=1`
prints, at compile time, the name-keyed binding operations in translated code
by operation, by the status of their function (optimized, environments,
fallback or opaque, with the reason) and by the binding they name (declared in
the same function, in an enclosing one, at script level, or nowhere: a global).
`FERROSCRIPT_BINDING_PROBE=1` also counts executions: each site increments its
category's counter, and each script's top-level code prints the counters when
it finishes (`=functions` keys them by function too). It changes code and
output; use a separate `FERROSCRIPT_CACHE_DIR`. `FERROSCRIPT_ENVIRONMENTS=0`
turns the new pass off for comparisons (with its own cache directory, since
the runtime is compiled with it too). `FERROSCRIPT_ENVIRONMENTS_DEBUG=1`
reports why a function is not analyzed and what ends each prologue, `=2` also
every binding operation the rewrite keeps.

Before the change, executed name-keyed binding operations were, by the
function that ran them: on the TypeScript compiler (Octane), 57% optimized
closures reading the namespace parameter (`TypeScript`) of a wrapper that was
eligible but had a fallback function in between, and 36% globals; on
prettier, 38% functions with parameter expressions (opaque), 23% optimized
closures reading vars of an enclosing fallback function, 16% functions with
lexical declarations; on app-classes, 76% methods of classes with private
fields (opaque); on app-functional, 53% functions with default parameters and
their parents; on pdf.js, 83% functions containing a named function
expression (opaque). The YouTube player script's top-level execution ran 42k
of them, 95% in functions made opaque by a parameter list with expressions in
a closure; each was expensive because its wrapper's environment holds
thousands of bindings.

## Design (`src/environments.rs`)

Each `new_scope` site of a function is a static environment (a *node*) whose
parent is the environment its operand holds. An abstract interpretation
follows `$scope` and every local that saves or restores it through the
structured control flow (blocks and their branches, loops to a fixed point,
`if`, and handlers, which can start wherever an exception can be raised), so
every binding operation knows which nodes its scope operand can be. A
function whose scope locals are used any other way, or that contains direct
eval, `with`, a module environment or raw instruction text, is left as it
was (`cache_fallback_bindings` still applies to it).

A node's *prologue* is the straight-line code after its creation that runs no
user code: parameters, hoisted vars and functions, `arguments`, predeclared
`let`/`const`/`class` and parameters of lists with expressions. Declarations
that follow user code in the same straight line, before any closure is
created or the scope changes (parameters after a default value or a
destructuring pattern), count too: nothing can see the environment yet, so
allocating them early is not observable. The pass allocates those bindings
with the environment, in the order the runtime would have appended them (so
name lookups by unoptimized code and the mapped arguments object, which
records slots, see the same layout), lexical ones holding the uninitialized
marker. Declarations elsewhere still append at run time. A reference then
resolves to the nearest node declaring its key, counting the created
environments in between:

- a prologue binding: a slot, `hops` parents up, or a Wasm local (below);
- a key a node declares outside its prologue: a name lookup starting at that
  node;
- beyond the function's own nodes: through the enclosing functions
  (`bindings::resolve_outer`), fully rewritten or keeping their environments,
  from `$parentScope`. An enclosing environment's entries are loaded once
  per activation, one local per distance, when nothing appends to that
  environment after its creation (its owner's code cannot run while this
  function does, but could while a native async function awaits); otherwise
  the slot is found from `$parentScope` at each access, after the value of
  a write. Globals stay name-keyed (or read directly, docs/global-reads.md),
  but the lookup starts past the environments that cannot hold the name.

Equivalent environments (a `for (let ...)` loop's first and per-iteration
copies) resolve to the same slot; a scope a loop leaves one level deeper each
iteration, through skipped environments, resolves too. Function-level vars,
parameters and functions that no closure, eval or `with` can reach become
Wasm locals; an environment left with no binding is not created (while-loop
iteration scopes, empty catch scopes). References (`fs_resolve_binding` and
its reads and writes) resolve once when all their uses agree. Writes to
constants throw after the TDZ check; a function's own name keeps the
runtime's sloppy/strict handling.

Lexical bindings are checked for the uninitialized marker on read and write,
inline (a runtime call cost about 40 instructions per read), except where a
flow-sensitive fact says the binding was initialized in the current
activation of its environment. Facts are killed when the environment is
created again, at loop heads for what the body creates, and on entry to
handlers; a renamed lexical binding reset at block entry kills its fact.

Not covered, and so still name-keyed: generator and legacy async functions
(their suspension lowering keeps scope storage), script top-level code (the
global scope is dynamic), module wrappers (import bindings are indirections
read through `fs_scope_read`), functions with direct eval or `with`, and
declarations that follow a closure creation or a branch in their
environment's code (catch parameters destructured with defaults that create
closures, for example). Their references still find every binding by name:
environments keep each binding's key.

## Results

Measured on the host the other lanes share (load 30-50 on 32 CPUs).
Instruction counts repeat to within 0.1%; cycles and wall time do not under
this load. Test262 in the shipping configuration (all 91,698 variants, on
trunk `75e7ad0f`): 91,595 pass, the same statuses as trunk's, and the same
for `language/` unoptimized (the pass only runs in the optimizing
configuration).

### Name-keyed binding operations

Executed (`FERROSCRIPT_BINDING_PROBE`, the workloads' quick iteration
counts, on `91d72761`, before trunk compiled global reads directly; before =
`FERROSCRIPT_ENVIRONMENTS=0` of the same build, which leaves the binding
optimizer as it was). "Non-global" is everything but
references to globals and script-level bindings, which this lane does not
resolve (the global read caches serve them):

| workload | all, before | after | change | non-global, before | after | global (unchanged lane) | of which in generators/async (kept) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-classes | 24,471,133 | 2,212,636 | -91% | 22,258,597 | 100 | 2,212,536 | 0 |
| app-functional | 26,520,412 | 1,935,138 | -93% | 24,585,274 | 0 | 1,935,138 | 0 |
| tooling-prettier | 30,951,612 | 2,196,542 | -93% | 28,769,170 | 14,100 | 2,182,442 | 9,078 |
| octane-typescript | 3,672,260 | 1,319,124 | -64% | 2,353,136 | 0 | 1,319,124 | 0 |
| octane-pdfjs | 29,576,270 | 4,148,249 | -86% | 25,428,103 | 92 | 4,148,157 | 0 |
| tooling-babel-parser | 4,601,601 | 1,624,301 | -65% | 2,977,300 | 0 | 1,624,301 | 0 |
| tooling-acorn | 7,193,044 | 1,504,500 | -79% | 5,688,544 | 0 | 1,504,500 | 0 |
| tooling-terser | 14,210,728 | 215,247 | -98% | 14,015,585 | 20,067 | 195,180 | 36 |
| app-vdom | 11,652,801 | 1,216,176 | -90% | 10,436,625 | 0 | 1,216,176 | 0 |
| app-generators | 5,859,324 | 2,275,638 | -61% | 4,978,966 | 1,395,280 | 880,358 | 9,640 |
| page-youtube-base | 42,416 | 548 | -99% | 41,869 | 1 | 547 | 0 |
| tooling-typescript-transpile | 25,000,807 | 254,758 | -99% | 24,860,421 | 114,290 | 140,468 | 2 |

What is left that is not global: app-generators' references in generator
functions (1.4 M); terser's and the TypeScript compiler's reads of function
declarations a function makes after it has created a closure (20 k, 114 k).

Static sites (`FERROSCRIPT_BINDING_REPORT`, translated code of each unit):

| workload | sites before | after | non-global before | after |
| --- | ---: | ---: | ---: | ---: |
| app-classes | 360 | 73 | 288 | 1 |
| app-functional | 577 | 77 | 500 | 0 |
| tooling-prettier | 14,351 | 559 | 13,821 | 29 |
| octane-typescript | 2,080 | 621 | 1,489 | 30 |
| octane-pdfjs | 7,121 | 667 | 6,459 | 5 |
| tooling-babel-parser | 2,628 | 171 | 2,457 | 0 |
| tooling-acorn | 1,610 | 100 | 1,510 | 0 |
| tooling-terser | 11,542 | 355 | 11,228 | 41 |
| app-generators | 249 | 95 | 191 | 37 |
| page-youtube-base | 70,487 | 5,258 | 65,691 | 462 |
| tooling-typescript-transpile | 148,417 | 1,701 | 147,065 | 349 |

### Instructions (release builds, `bench.py run --engines ferro --quick`)

Against trunk `75e7ad0f`, which already compiles references that no
enclosing scope can bind to direct global reads (docs/global-reads.md):

| workload | instructions/iter, trunk | this branch | change | cycles/iter change | compile instructions | native code | vs QuickJS-NG instructions, trunk | this branch |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| tooling-typescript-transpile | 5.328 G | 3.527 G | -33.8% | -18.9% | +7.1% | +12.7% | 2.72x | 1.80x |
| tooling-prettier | 23.329 G | 18.656 G | -20.0% | -41.9% | +6.6% | +9.8% | 3.25x | 2.60x |
| octane-pdfjs | 8.404 G | 6.488 G | -22.8% | -23.6% | +6.7% | +7.1% | 2.19x | 1.69x |
| app-classes | 1.043 G | 0.741 G | -29.0% | -23.3% | +8.3% | +5.9% | 3.67x | 2.61x |
| tooling-postcss | 7.691 G | 5.162 G | -32.9% | -32.4% | +6.2% | +9.6% | 3.55x | 2.39x |
| tooling-terser | 18.634 G | 15.544 G | -16.6% | +3.6% | +7.5% | +9.3% | 3.56x | 2.97x |
| tooling-csso | 22.450 G | 17.339 G | -22.8% | -8.4% | +0.2% | +5.6% | 3.10x | 2.40x |
| app-functional | 1.660 G | 1.346 G | -18.9% | -44.1% | +8.2% | +7.8% | 2.33x | 1.89x |
| app-async | 0.388 G | 0.345 G | -11.2% | -33.6% | -3.1% | -3.7% | 0.90x | 0.80x |
| app-vdom | 2.718 G | 2.352 G | -13.5% | -12.3% | +1.7% | +2.0% | 1.95x | 1.69x |
| app-mapset | 2.362 G | 2.087 G | -11.7% | -3.8% | +3.3% | -0.5% | 1.81x | 1.59x |
| tooling-acorn | 21.000 G | 20.350 G | -3.1% | +6.4% | +2.7% | +1.2% | 4.32x | 4.18x |
| tooling-babel-parser | 34.732 G | 34.197 G | -1.5% | +16.1% | +6.2% | +6.5% | 5.54x | 5.46x |
| octane-typescript | 62.584 G | 61.078 G | -2.4% | +14.4% | -1.2% | -0.0% | 2.97x | 2.90x |
| zoo-richards | 0.111 G | 0.111 G | -0.0% | +48.5% | -1.1% | -3.1% | 2.02x | 2.02x |
| zoo-deltablue | 0.198 G | 0.198 G | +0.0% | +44.2% | -1.0% | -1.3% | 2.06x | 2.06x |
| zoo-navier-stokes | 1.186 G | 1.177 G | -0.7% | +29.9% | -2.7% | -1.4% | 0.93x | 0.92x |

Geometric means over these 17: instructions -14.9%, cycles -8.6%, compile instructions +3.2%, native code +3.8%.

Against `91d72761`, before those global reads, over 30 workloads: the
TypeScript compiler (transpile) -86.3% (25.4 G to 3.5 G per iteration),
prettier -51.2%, pdf.js -40.2%, app-classes -35.1%, postcss -33.5%, terser
-24.7%, csso -24.1%, app-functional -23.9%; geometric mean -17.3%. The
workloads whose bindings were already resolved (the Zoo programs, esprima,
uglify) are unchanged. Cycles and wall time moved by up to 50% either way on
the Zoo programs with unchanged instructions: the host's load, not the
change.

A closure's read of a captured binding, per call of a closure in a loop
(instructions, including the call; trunk / this branch): parameter 479 /
476, `var` 573 / 570, `let`, `const` and block `let` 1,015 / 574 (the inline
TDZ check costs 4), loop `let`, catch parameter and a function that declares
a class 1,015 / 570. A 100-iteration counting loop in a function that
declares a class: 4,508 / 222 (138 without the class).

### The YouTube watch page

`bench.py page`, release, trunk / this branch, median of 3 warm runs: a
cached visit of the full page 1.13 / 1.10 G instructions, the external
scripts alone 0.45 / 0.43 G, the DOM shim and base.js 0.40 / 0.38 G. Trunk's
direct global reads had already removed most of what the page's top level
spent in name-keyed lookups (42 k of them on `91d72761`, 1 left here). A
first visit, which compiles every script, costs more: 274 / 326 G
instructions and 1,890 / 2,019 MiB peak, Wasmtime compiling base.js's 7%
larger native code (measured before the compile fix below).

### Costs

- Compile (`compile --link runtime`, release, instructions): the YouTube
  player script 80.2 G to 82.8 G (+3.3%), prettier 11.4 G to 12.0 G (+5.1%),
  the TypeScript compiler 90.8 G to 89.1 G (-1.8%: fewer declaration calls
  to compile); the Zoo programs and `print(1)` as whole modules (where the
  runtime's prelude is rewritten too) +0.6-1.0%. Of base.js's 2.2 s of
  binding passes (`test262` profile), the analysis takes 0.3 s and the
  rewrite 0.26 s; the initialization facts are kept only for bindings that
  can be uninitialized, which had cost 3 s there when kept for every var. (The
  compile column of the table above was measured before that, at +6-8% for
  the bundles.)
- Output: Wasm units +2% for the bundles (prettier 2,246,904 to 2,293,844
  bytes), -0.5% for the Zoo whole modules; native code +3.8% geometric mean,
  +6-13% for the bundles: a slot access is a bounds-checked load where a
  call was, and lexical reads carry their inline check. The YouTube player
  script's native code grows 7% (67.8 to 72.7 MB). Peak RSS of cached runs
  moves within the noise of file-backed pages; anonymous memory is unchanged
  (3.7 MiB after `print(1)`'s top level either way).
- Environments are allocated with exact capacity at creation, instead of
  growing from 8 entries; empty ones are not allocated at all.
- The perf gate (`scripts/perf-gate.py` against trunk `a2afdbf4`, whole
  modules): passes; Zoo instructions unchanged except NavierStokes +0.7%
  (whole modules only, from the prelude's rewritten code; in units, the
  shipping mode, -0.7%). Compile instructions +0.3-0.6%, Wasm bytes -0.3 to
  -0.5%.

