# Name-keyed variable access: sizing, and two fixes

Lane `agent/var-slots`, from main `d3702b1a` (2026-11-10). How much of each
execution mode goes to reading and writing JavaScript variables by name
(`get_variable` and the helpers it calls, instead of a Wasm local, a Scope
slot or a validated global record), which source-level variables those are,
why the compiler sends them there, and two contained fixes for native code.

Commits: `8b0326ef` (literal initializers hoist), `6257beb6` (environments
pass follows the oxc frontend's scope snapshots and class creations).
Regressions: `tests/js/var-literal-hoisting.js`,
`tests/js/snapshot-environments.js`.

## Method

- **Counts**: `taskset -c 14 perf stat -e instructions:u`, `NAME.n.js` minus
  `NAME.0.js` of `/data/ferro-agents/shared-bench/wl` (app-mapset,
  app-number, app-templating from the lane's scratch copies), release CLI,
  warm private cache per binary and mode. Modes: native (`run`), tiered
  (`run --tiered`, `FERROSCRIPT_TIER_DETERMINISTIC=1`), interpreter
  (`FERROSCRIPT_TIER_THRESHOLD=inf run --tiered`). Interpreter and tiered
  counts repeat to the instruction / within 0.03%.
- **Shares**: `perf record -e instructions:u -F 2900 --call-graph fp
  --user-callchains` with `FERROSCRIPT_PERF_MAP=1`; a sample is variable
  access when its stack, from the leaf up to the first JS or call-protocol
  frame (`fs_tier0_loop`, `fs_call_*`, `fs_scalar_body_*`), contains one of
  `get_variable`, `get_variable_slow`, `variablemap_get/set`,
  `assign_variable`, `fs_scope_*`, `fs_resolve_binding`,
  `fs_get/put_binding_reference`, `fs_binding*`, `fs_declare*`,
  `fs_global_get/typeof/resolve*`, `fs_global_own_property*`. This is
  inclusive (it counts `fs_string_hash`, `fs_string_equals_memory` under
  them), so it is higher than the self-time shares quoted earlier. 1,500–9,000
  samples per profile: about ±1 point.
- **Census (native)**: the existing `FERROSCRIPT_BINDING_PROBE=functions`
  (src/binding_report.rs) counts every name-keyed operation left after the
  binding passes, by operation, function status and where the binding is
  declared. A temporary extension (not committed) added the binding's name,
  the owning function's status for outer bindings, and `fs_global_get`/
  `fs_global_typeof`/`fs_global_resolve_binding` sites. With a temporary
  `FERROSCRIPT_PROBE_NO_BINDINGS` (all functions left opaque) the same probe
  counts every identifier operation of the program, which gives the census
  for the interpreter: tier 0 reads a function's own bindings by name when
  the function has its own Scope (`Body::own_scope`: it creates closures,
  observes `arguments`, has non-simple parameters, eval, or over 512
  bindings), and every capture and global by name (`Op::Read` →
  `get_variable`).
- **Census (tiered)**: the call-graph caller of the variable-access helper:
  `fs_tier0_loop` (interpreted code) or a promoted body.
- **Per-access cost**: micro-loops, 2,000 calls × 1,000 iterations × 4 reads
  (`c = X`) minus the same loop reading a constant in the same kind of
  function (`c = 1`), divided by 8 M; each also minus its 0-call file.
  Node 26.13 `--jitless` and QuickJS-NG on the same files, reported relative
  to a local read.

## Where it goes (before, `d3702b1a`)

Variable-access share of all instructions (n.js run, inclusive):

| workload | native | tiered | interpreter |
| --- | ---: | ---: | ---: |
| app-objects | 5.8% | 11.2% | 21.1% |
| app-classes | 9.0% | 3.9% | 19.1% |
| app-mapset | 20.1% | 15.5% | 23.4% |
| tooling-acorn | 8.3% | 0.7% | 5.6% |
| app-number | 4.0% | 9.8% | 13.3% |
| app-templating | 0.5% | 3.8% | 13.3% |
| app-vdom | 2.0% | 8.4% | 12.0% |

## Per-access cost (instructions, measured)

| kind (micro) | native | tiered | interpreter | node --jitless | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: | ---: |
| local / slot | 0 | 0 | 0 (register) | 0 | 0 |
| (a) top-level `var` read in a function | 9 | 10 | 654 | 3 | 2 |
| (b) top-level `let` read in a function | 164 | 204 | 520 | 6 | 5 |
| (f) builtin global (`Math`) | 9 | 10 | 586 | 23 | 57 |
| (c) capture, 1 hop, owner analyzable | 2 | 2–3 | 279 | 3 | 2 |
| (c) capture whose owner was opaque (oxc snapshot / class) | 282 | 2 (parent interpreted, slot placed) | 279 | 3 | 2 |
| (d) own binding of a function with direct `eval` | 284 | 284 | 255+ | 20 | 0 |
| own binding of a closure-creating function | 0 | 0 | 255+ | 1 | 0 |
| (g1) own `var x = []` after a loop | 280 | 280 | 0 | 1 | 0 |
| (g2) own binding of a function with a `continue` past a `for-in` | 285 | 284 | 0 | -2 | 0 |

Interpreter rows are relative to a register read (a register read is 39
instructions cheaper than the `c = 1` baseline); "255+" is relative to a
constant read in the same own-Scope function, whose loop variable reads and
`c` writes are themselves by name. Node and QuickJS rows are relative to a
local read. A by-name read is one `get_variable` call: `variablemap_get`
on each Scope from the reference outward (hash, 512-entry slot cache, linear
scan on a miss), then the global environment.

## Census and the rule behind each kind

Dynamic name-keyed operations per n.js run (native: what the binding passes
left; reads, writes and declarations), with the share of native
instructions they cost (count × measured per-access cost ÷ n−0
instructions; an estimate, checked against the A/B below):

| workload | (g2) own, fn with oxc loop snapshot | (c3) capture, owner with class scope | (g1/c1) late literal declaration | (f) builtin via record | other |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-objects | – | – | 2.67 M (6.4%) | 0.98 M (0.1%) | – |
| app-classes | – | 3.47 M (8.2%) | 0.17 M (0.4%) | 2.21 M (0.2%) | private names 2.0% (measured) |
| app-mapset | 4.80 M (9.9%) | 5.42 M (11.2%) | 2.10 M (4.3%) | 0.25 M | – |
| tooling-acorn | 3.35 M (7.8%) | – | 1.93 M (4.4%) | 1.50 M (0.1%) | 0.11 M (0.3%) |
| app-number | – | – | 2.19 M (4.1%) | 6.96 M (0.4%) | – |
| app-templating | – | – | 0.14 M (0.4%) | 1.63 M (0.1%) | – |
| app-vdom | 0.26 M (0.8%) | – | 0.30 M (0.9%) | 1.22 M (0.1%) | 0.05 M (0.1%) |

Top-level `var`/function reads (a), top-level lexicals (b), eval/`with`
scopes (d) and module bindings (e) are under 100 dynamic operations in every
workload: each wraps its code in an IIFE, so its "globals" are captures, and
none uses eval, `with` or modules in hot code.

Why each kind went by name:

- **(g1/c1) Late literal declarations.** `var x = []` (or `{}`, or any value
  whose code ends with a zero-result instruction) emits
  `declare_variable($scope, key, VALUE, VAR)` where VALUE ends with
  `local.get $literal_array; ref.null; local.set $literal_array` (releasing
  the temporary). `tarnik_ast::cursor::arguments_before` attaches leading
  zero-result instructions to the following argument, so the hoisting
  transformer (`gather_declarations`) read argument 3 as `ref.null;
  local.set; i32.const 4`, found no kind constant, and left the declaration
  where it was. The environments pass then saw a declaration outside the
  prologue ("late", `src/environments.rs` `layout`) and kept every reference
  to the key name-keyed (`Resolved::Dynamic`), and so did every child
  reading it (c1). When only straight-line code preceded the declaration the
  pass still placed it, which is why the simplest cases were fast. It was
  also wrong: a read before the declaration found an outer binding of the
  same name (`function f(){ for(;;){break} var r = x; var x = []; }` read
  the global `x`).
- **(g2/c2) Functions with an oxc loop snapshot.** A loop body that changes
  `$scope` and branches out (a `continue`, or a `for-in`, whose lowering
  restores `$scope`) saves `$scope` in a nullable `$oxc_loop_scope` and
  restores it with `local.get; ref.cast (ref $Scope); local.set $scope`,
  then releases it with `ref.null; local.set`. The environments pass
  accepted only a direct `local.get`→`local.set` copy ("scope written from
  RefCast"), and `reference_locals` took every local assigned a null for a
  binding-reference local, so the snapshot was not even a scope local. The
  binding optimizer's own allow-list (`scope_snapshots` in src/bindings.rs)
  names only the old frontend's snapshot locals. The whole function was
  opaque: all its bindings by name, and every closure reading them.
- **(c3) Functions declaring a class.** The class scope uses the same
  nullable snapshot (`$oxc_outer_class_scope`), an implicit constructor is
  created by `$fs_tier0_default_base_function($scope, …)` /
  `…_derived_function`, and static field initializers are function bodies
  called directly with `$scope` as their `$parentScope`
  (`oxc_static_fields_call`). None of the three was modeled, so a module
  pattern IIFE holding a class made every function in it read the module's
  state by name (app-classes' `actors`, `shapes`, `Actor`; app-mapset's
  `tokens`, `requests`).
- **(f) Builtin globals** resolve through the per-site global records
  (docs/global-reads.md): 9 instructions, already near the achievable cost.
- **Private names** (`#x`): `fs_private_environment_at` looks the private
  environment up by name (`variablemap_get`); 2% of native app-classes,
  not addressed.
- **Interpreter**: every capture and global is `Op::Read` (`get_variable`
  with the name), and a function with its own Scope reads even its own
  bindings by name (src/tier0.rs `identifier`, `own_scope`). Tier 0 has
  registers only for functions without one.
- **Tiered promoted code** compiles like native, so it had (g1) and (g2)
  too; its captures from interpreted parents use the parent's Scope slot only
  when the parent's layout is recorded exactly (docs/tier0-capture-slots.md);
  a deferred or creation-plan parent still sends them by name.

## Sizing: kind × mode

Share = of the workload's n−0 instructions (range over the seven
workloads); "now" and "achievable" are per access. Measured: per-access
costs, native and tiered A/B results; estimated: the per-kind shares
(census count × micro cost), and the interpreter split (approximating
tier 0's `own_scope` by "creates closures").

| kind | mode | share (before) | cost now | achievable | recoverable |
| --- | --- | --- | ---: | ---: | --- |
| g1/c1 late literal declaration | native | 0.4–6.4% (objects 6.4, acorn 4.4, mapset 4.3, number 4.1) | 280 | 0 (local) / 2 (slot) | all: **fixed** |
| g1/c1 | tiered | same functions once promoted (objects ~8, number ~3) | 280 | 0 / 2 | all: **fixed** |
| g1/c1 | interpreter | 0 | 0 (register) | – | – |
| g2/c2 oxc loop-snapshot function | native | 0–9.9% (mapset 9.9, acorn 7.8, vdom 0.8) | 285 | 0 / 2 | all: **fixed** |
| g2/c2 | tiered | mapset ~5 (deepWalk) | 284 | 0 / 2 | all: **fixed** |
| c3 class-scope owner | native | 0–11.2% (mapset 11.2, classes 8.2) | 282 | 2 | all: **fixed** |
| c3 | tiered | ~0 (owner interpreted, slots placed) | 2 | 2 | – |
| c captures from a deferred / plan parent | tiered | 0.2–7.3% (vdom 7.3, number 5.5, objects 4.9, mapset 4.6, after the fixes) | ~280 | 2–3 | ~all (creation plans recording environments) |
| interpreted code, all kinds | tiered | 0.4–4.7% | 255–650 | ~10–40 (slot op) | most |
| own bindings of own-Scope functions | interpreter | 1–20% (objects ~20, mapset ~18, classes ~13) | 255+ | 0 (register) / ~10 (slot op) | most |
| c captures | interpreter | 2–6% | 279 (1 hop) | ~10 (hops + slot op) | most |
| f builtin globals | interpreter | 0.5–8.4% (number 8.4) | 586 | ~15 (cached record op) | most |
| f builtin globals | native, tiered | 0.1–0.4% | 9 | 9 | – |
| a top-level var / b top-level let | all | <0.01% | 9 / 164 native; 654 / 520 interpreter | 9 / ~10 | – here |
| d eval / with | all | 0 | 284 | – (general path kept) | – |
| private names | native | classes 2.0% | `variablemap_get` | slot | 2% of classes |

The interpreter's measured totals (21.1, 19.1, 23.4, 5.6, 13.3, 13.3, 12.0%)
match the estimate of these rows within about ±40% per workload.

## Changes

### `8b0326ef` Hoist var declarations initialized with array and object literals

`oxc_variable` (vendor/jawsm/src/oxc.rs) passes an initializer whose code
ends with a zero-result instruction through `$declaration_value`, as it
already did for spread and suspending initializers, so the declaration's
arguments split exactly: the hoisting transformer hoists it, and the binding
passes give it a local or a slot. This also fixes the read-before-declaration
bug above. Cost: one local and two moves per such declaration in the Wasm,
which Cranelift removes.

### `6257beb6` Follow the oxc frontend's scope snapshots and class creations

`src/environments.rs`:

- `local.get S; ref.cast (ref $Scope)` or `ref.as_non_null; local.set T`
  between scope locals is a copy, like `local.get S; local.set T`.
- `ref.null; local.set S` of a snapshot (a local that also saves `$scope`)
  is a release: it holds no environment until saved again (locals' values
  are joined flow-insensitively, so this adds nothing), and such a local is
  no longer taken for a binding-reference local.
- `$fs_tier0_default_base_function` / `…_derived_function` are numbered and
  kept (`Kind::Keep`): closures whose bodies read no binding.
- A direct call of a function body with a scope local as its `$parentScope`
  records that body as a child created at the call (as `$new_function`
  does), so its outer references resolve through this function's nodes, and
  what it reads stays in Scope storage.

Functions with direct eval, `with`, or other unmodeled scope uses still fail
the analysis and keep the general path; generators and async functions are
not analyzed at all (unchanged). Remaining unanalyzed in the regression:
`for (let …)` with a `continue` past a `for-in` ("extract_parent_scope
result").

Cache identity tags: `variable-slots-literal-declarations-v1`,
`variable-slots-snapshot-environments-v1`.

## Results

Instructions:u, n − 0, against `d3702b1a` (`c1` = `8b0326ef` alone; final =
`6257beb6`); digests unchanged everywhere:

| workload | mode | before | after c1 | final | change |
| --- | --- | ---: | ---: | ---: | ---: |
| app-objects | native | 11.535 G | 10.669 G | 10.669 G | −7.5% |
| app-classes | native | 11.924 G | 11.810 G | 10.877 G | −8.8% |
| app-mapset | native | 13.706 G | 13.252 G | 10.553 G | −23.0% |
| tooling-acorn | native | 12.201 G | 11.595 G | 10.669 G | −12.6% |
| app-number | native | 15.079 G | 14.438 G | 14.438 G | −4.3% |
| app-templating | native | 10.846 G | 10.695 G | 10.694 G | −1.4% |
| app-vdom | native | 9.919 G | 9.687 G | 9.580 G | −3.4% |
| app-objects | tiered | 14.468 G | 13.276 G | 13.272 G | −8.3% |
| app-classes | tiered | 15.695 G | 15.621 G | 15.624 G | −0.5% |
| app-mapset | tiered | 16.451 G | 15.878 G | 14.731 G | −10.5% |
| tooling-acorn | tiered | 23.347 G | 23.317 G | 23.330 G | −0.1% |
| app-number | tiered | 20.747 G | 20.168 G | 20.168 G | −2.8% |
| app-templating | tiered | 13.761 G | 13.744 G | 13.742 G | −0.1% |
| app-vdom | tiered | 14.229 G | 14.184 G | 14.049 G | −1.3% |
| app-objects | interpreter | 28.255 G | | 28.253 G | −0.0% |
| app-classes | interpreter | 32.315 G | | 32.320 G | +0.0% |
| app-mapset | interpreter | 32.290 G | | 32.300 G | +0.0% |
| tooling-acorn | interpreter | 33.671 G | 33.761 G | 33.777 G | +0.3% |
| app-number | interpreter | 48.724 G | | 48.706 G | −0.0% |
| app-templating | interpreter | 21.806 G | 21.445 G | 21.444 G | −1.7% |
| app-vdom | interpreter | 36.253 G | | 36.213 G | −0.1% |

The interpreter changes come from commit c1 and are reproducible to the
instruction; the acorn difference is mostly GC (marking and minor
collections, +42 M of the +105 M in a sampled diff), presumably from runtime
and island code compiled through the same frontend; not investigated
further.

After the fixes, native code has no name-keyed operations left in six of
the seven workloads (probe: only global-record reads); app-classes keeps
2.0% in private-name lookups and app-number 1.0% in `fs_global_get` (global
reads whose record fell back to the runtime lookup, in `function-126`,
`toIntegerOrInfinity`, `makeDateFromParts`). The micro costs of g1, g2, c2 and c3 fall to 0–2
instructions in native and tiered code.

tooling-acorn compilation (unit only, runtime cached): 12.057 G → 12.144 G
instructions (+0.7%), task-clock 1.01–1.02 s → 1.03–1.04 s; unit Wasm
1,253,369 → 1,255,061 bytes (+0.13%).

## Remaining costs and next steps

- **Tiered: captures from deferred and creation-plan parents** are now the
  largest tiered item (vdom 7.3%: `walk`; number 5.5% and mapset 3.9%:
  the prelude's `Math.random` closure over `seed`; objects 4.9%:
  `deepEqual`, `deepClone`). docs/tier0-capture-slots.md's proposal applies:
  plans record each child's creation environments, and the plan-versus-
  emission test checks them.
- **Interpreter**: the whole name-keyed share (6–23%) remains. Tier 0
  already knows each own-Scope function's layout (`scope_keys`) and, for
  exact parents, the hops and slots of captures (the capture-slots walk):
  a slot opcode (`hops`, `slot`) for own bindings of own-Scope functions and
  for captures with exactly recorded owners, and a global-record opcode for
  names no enclosing scope can bind (with the direct-eval guard
  docs/tier0-fast-paths.md describes), would replace 255–650 instructions
  with a few dozen.
- **Top-level `let`/`const` reads** cost 164 instructions in native code
  (the global record is null for lexical entries, so every read is
  `fs_global_get`); unused by these workloads, but common in unwrapped
  scripts.
- **Private names** (app-classes 2.0%).
- `tarnik_ast::cursor::arguments_before` attaches leading zero-result
  instructions to the following argument, so any call with an argument after
  an array or object literal mis-splits. The fix here is at the one site
  that mattered; other passes that read arguments after a literal could
  have the same blind spot.
