# Why `run --tiered` trails `run`, and capture slots for promoted bodies

Measured 2026-11-09/10 on main 7884bcd2 (release CLI, `taskset -c 14`,
`perf stat -e instructions:u,cycles:u`, N iterations minus 0 iterations of
`/data/ferro-agents/shared-bench/wl/*.js`, warm private cache per binary).
`perf` attribution: `perf record -e cycles:u -F 2900 --call-graph fp
--user-callchains` with `FERROSCRIPT_PERF_MAP=1`; each sample is classified
by its stack (scripts in the lane's scratch directory, not committed).

## Where a tiered run's cycles go

Samples of `perf record` (n.js minus 0.js), as a share of the tiered run.
"Interpreter" is every sample whose innermost JavaScript frame is
`fs_tier0_loop` (the loop and the runtime helpers it calls); "native JS"
is the promoted code itself; "runtime" is runtime code called from promoted
code, split into by-name scope reads (`get_variable`, `get_variable_slow`,
`fs_scope_read` called directly from JS code), the call protocol
(`fs_call_scalar*`, `fs_scalar_fallback`, `call_function`) and the rest.
"Compile" is the background tier-up thread (Ferroscript passes and
Cranelift, 62–68% Cranelift); with one CPU it competes with the guest.

| | app-vdom | tooling-acorn | zoo-richards | app-objects |
| --- | ---: | ---: | ---: | ---: |
| compile (worker thread) | 17.2% | 28.6% | 13.0% | 8.3% |
| interpreter (loop + helpers) | 8.4% | 16.5% | 9.9% | 13.6% |
| native JS code (self) | 13.3% | 14.2% | 38.3% | 6.3% |
| runtime: by-name scope reads | 9.0% | 5.0% | 0.0% | 11.9% |
| runtime: call protocol | 12.1% | 8.6% | 14.6% | 4.8% |
| runtime: other | 31.3% | 17.6% | 23.4% | 49.0% |
| GC (host) | 7.6% | 8.5% | 0.0% | 4.8% |
| tiered samples / native samples | 2701 / 1854 | 4300 / 2124 | 1450 / 1081 | 2333 / 1724 |

Against plain `run` (all native, warm cache, so no compilation at all):

- **Compilation** is the largest single difference on one CPU: 465, 1231,
  188 and 193 samples, none in plain `run`. Tier-up batches are not cached
  across runs, and `--tiered` uses one function per batch
  (`batch_bytes = 1`, 23 batches and 144 functions for acorn).
- **The interpreter's share falls to about 1% after warm-up** in app-vdom
  (0.2 s), zoo-richards and app-objects (0.3 s). tooling-acorn's falls the
  same way during its iterations, but its digest (`check`: `digestAst`, an
  explicit-stack loop called once) runs entirely interpreted at the end: 337
  samples, 7.8% of the tiered run. Without on-stack replacement a function
  called once never leaves tier 0, whatever the threshold.
- **By-name scope reads**: promoted bodies of functions nested in an
  interpreted parent read every captured variable with `get_variable`, a
  name lookup walking the scope chain, because direct preparation placed
  all non-global captures as `Placed::NONE` (native `run` resolves them to
  fixed slots at compile time). The module pattern makes this common: an
  IIFE that runs once stays interpreted forever, so every function in it
  reads its siblings and module state by name. In the steady state this is
  13% of app-vdom's samples and 15% of app-objects'; tooling-acorn spends
  51 samples per iteration on it against native's 21.
- **Cross-unit calls** (zoo-richards): promoted functions call each other
  through `fs_call_scalar0/1/2` (+181 samples), where native `run` makes
  direct calls inside one unit, guarded for assigned methods, and Wasmtime
  inlines them. Each tier-up batch is its own module, so neither applies.

Tiered native code is otherwise compiled like `run`'s: tier-up batches of a
tiered program use the full tier (`Program::batch_full_tier`: Cranelift
`OptLevel::Speed`, module inlining) and the unit-local read entries
(`inline_loop_reads(.., true, false)`); only preparation-context batches use
the quick tier. What differs is the unit boundary: native JS self time is
about equal in tooling-acorn's steady state (144 vs 140 samples per
iteration) but higher in app-vdom (358 vs 272 over the run, including
warm-up), and calls between promoted functions cannot be direct or inlined
(the call protocol above).

## The change: capture slots

`tier0::direct::CaptureSlots` places a capture in the Scope slot where the
interpreter keeps it, when every interpreted ancestor's storage is recorded
exactly:

- A promoted body's closures are all created by interpreted creations in
  the parent's bytecode: a parent promoted later compiles its children into
  its own unit (their code is that unit's, compiled with its own layout),
  and a parent with no bytecode body stops the walk.
- From the closure's scope outward, the interpreter's storage is: a named
  function expression's one-binding Scope (the recipe's `$new_scope`), the
  lexical environments open at the creation (`Creation::environments`; slot
  0 holds the layout, bindings from slot 1), then the function's own Scope
  (`scope_keys` in order, then an implicit `arguments`).
- The walk stops, keeping the by-name read, at deferred bodies and creation
  plans (their creations record no environments, and preparsed plans do
  open nested environments at first call), parameter expressions,
  dynamic bindings (eval, with; the script then has no capture list at all),
  creations outside the creation list (class members, islands), a function
  created at sites with different environments, duplicate keys, and the
  script root's own bindings (global names, which are not captures here).

This is the layout the old preparation path's `tier0::owners` gave native
children of interpreted parents. `FERROSCRIPT_LAZY_STATS=1` reports how many
capture keys were placed (`ferroscript-direct: ... (N in interpreted slots)`).
Cache identity tag: `tier0-interpreted-capture-slots-v1`.

Regression: `tests/js/tier0-capture-slots.js` (module pattern, named
expressions, shadowing, block and per-iteration lexicals, TDZ, writes,
const assignment, captured `arguments`, three levels, closures created
before and after their parent is promoted). Its parents carry an unused
generator so that their bytecode is emitted at preparation; all 25 of its
capture keys are placed. Output is the same from Node, plain `run`, and
`--tiered` at thresholds 1, 2, 50, 1000 and inf, with and without
`FERROSCRIPT_TIER_DETERMINISTIC=1`.

## Results

Instructions:u, N minus 0, tiered (two runs each; deterministic to ~0.3%):

| Workload | before | after | change |
| --- | ---: | ---: | ---: |
| app-vdom | 17.48 G | 16.60 G | −5.0% |
| tooling-acorn | 20.59 G | 19.14 G | −7.1% |
| zoo-richards | 9.79 G | 9.74 G | −0.5% |
| app-objects | 16.57 G | 15.79 G | −4.7% |
| app-classes | 15.60 G | 14.77 G | −5.3% |
| app-functional | 26.20 G | 25.85 G | −1.3% |

Placed keys: app-vdom 71 of 132, tooling-acorn 354 of 370, app-objects 29
of 32. Plain `run` is unchanged (identical instruction counts: 12.762,
12.374, 7.809, 12.761 G). Tier-up Wasm and native code sizes change by under
0.6% (acorn: Wasm −0.6%, native +0.6%; richards identical).

Cycles:u, N minus 0, tiered, nine alternating runs each on a loaded host
(load average 10–27; minimum and median):

| Workload | before min / median | after min / median | change (min / median) |
| --- | ---: | ---: | ---: |
| app-vdom | 4.65 / 4.73 G | 4.47 / 4.60 G | −3.8% / −2.7% |
| tooling-acorn | 6.97 / 7.15 G | 6.72 / 6.83 G | −3.6% / −4.5% |
| zoo-richards | 2.54 / 2.57 G | 2.52 / 2.57 G | −0.7% / +0.3% |
| app-objects | 4.07 / 4.19 G | 3.89 / 3.98 G | −4.4% / −5.2% |

By-name scope-read samples from promoted code after the change (n minus
0): app-vdom 243 → 148, app-objects 278 → 181 (native `run`: 102),
tooling-acorn 217 → 5 (native `run`: 143). Preparation cost: an uncached
tooling-acorn 0.js preparation runs 0.004% more instructions (+119 K),
app-vdom's +25 K.

## Remaining costs and next steps

- **Creation plans.** app-vdom places only 71 of 132 keys: the rest have a
  deferred ancestor. Allowing plans needed their creations' environments,
  which plans do not record; an attempt that assumed none read the wrong
  slot for a closure created in a `for (let …)` loop of a preparsed plan
  (vdom −9.1% instructions, but incorrect). A plan could record, per child,
  the lexical environments its first-call emission opens (the emitter
  already computes them), and the test that compares plans with their
  emission could check them.
- **Compilation**: 8–29% of one-CPU cycles, all of it repeated on every
  run. Caching tier-up batches' native code (docs/lazy-native-cache.md's
  exact-link-state design) or larger batches would cut it; the quick tier
  would trade it for slower steady code.
- **One-shot loops** (acorn's digest): only on-stack replacement helps.
- **Cross-unit calls** (richards): a guarded `call_ref` to a callee known at
  the batch's compile time, or compiling hot callers and callees in one
  batch, would recover direct calls.
