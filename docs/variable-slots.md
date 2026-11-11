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

# Interpreter: cached variable sites

Lane `agent/var-slots`, from `5cc02baa` (the two fixes above merged with
main). In tier 0 every capture and global was `Op::Read name`
(`get_variable`: `variablemap_get` on each Scope up the chain, then the
global environment), and a function with its own Scope (any closure,
`let`/`const`/class, catch parameter or observed `arguments`) read and
wrote even its own variables that way: 255–650 instructions an access,
against 2–6 over a local in node `--jitless` and QuickJS-NG.

## Design

**Where a binding is.** Each interpreted Scope keeps its bindings in a dense
entries array, `[metadata, value]` pairs: a function's own Scope in
`scope_keys` order, a lexical environment with its layout in slot 0, a
named function expression's Scope with its name in slot 0. When no code can
add or remove a name from any Scope between a site and its binding, the
binding is found the same number of Scopes up (`hops`), at the same slot, on
every execution of the site: the Scopes between are created by the same
static sites, with the same layouts. That holds when the site's function and
every enclosing function have no direct `eval` (a sloppy eval can add a
`var` to its function's Scope) and no `with`, and the code is not eval code
(the same eval body can run under different callers, and its unresolved names
may resolve in theirs). Annex B copies, `arguments`, catch parameters and
block functions are all predeclared in their Scopes; private environments
append only an internal key.

**Sites cache it, rather than the emitter predicting it.** The emitter's
static model knows its own function's environments but not an enclosing
interpreted function's (a deferred or plan parent has not even been emitted
when the child is), and a wrong `hops` could land on another binding of the
same name. So instead of encoding `(hops, slot)` at emission, a cached site
carries a 4-byte cache word, 0 when emitted. The first execution looks the
name up by name (the same walk as `get_variable`), and stores
`(hops + 1) << 16 | slot` for a binding in a non-global Scope, or −1 for a
read that reached the global Scope with no binding on the way. Later
executions walk `hops` parents from `$scope` and check, before using the
slot, that it is inside the Scope's `size`, that the Scope is not the global
one, and that the slot's metadata key is the site's name; anything else takes
the by-name path again, which also refills the cache. The check makes a
stale or mistaken cache a slow path, never a wrong binding, unless a
different binding with the same name sat at the same slot of the same depth,
which the static-chain condition rules out.

**Opcodes** (appended after `Uint32`, so no existing opcode moves):

| opcode | operands | length | replaces |
| --- | --- | ---: | --- |
| `ReadCached` | name u32, cache u32 | 9 | `Read` |
| `WriteCached` | name u32, cache u32 | 9 | `Resolve`+`Store reg` … `Write name reg`; `WriteVar` |
| `InitCached` | name u32, flags u8, cache u32 | 10 | `InitLexical` |

Each handler is one call (`fs_tier0_read_cached`, `fs_tier0_write_cached`,
`fs_tier0_init_cached`, src/tier0/runtime.rs), like the `get_variable`
handler it replaces; the loop gains no locals. Jump targets are raw code
offsets computed as code is appended, and nothing patches these operands
after emission, so the longer encodings need no label tracking. No handler
text has comments or a line-leading `br`.

**Semantics kept:**

- *TDZ.* A read or write that finds the uninitialized marker takes the
  by-name path, which throws the ReferenceError; `InitCached` stores only
  over the marker with matching flags (what `fs_declare_binding` does), else
  calls `declare_variable`.
- *const* and a sloppy function's own name (flags bit 0): writes take the
  by-name path (TypeError, or silently ignored).
- *Globals.* A read cached as −1 calls `get_variable(global_scope, name)`,
  the global read cache with its epoch validation: global `var`/function
  redeclared by a later script, `globalThis.x = …`, `delete`, accessors on
  the global object, global lexicals and `typeof undeclared` behave as
  before. Writes cache only non-global bindings, and are emitted only for
  names oxc resolves to a declaration below the script's top level (never
  unresolvable, never global), so resolving the reference when the value is
  written instead of before evaluating it is not observable; assignments to
  globals and unresolved names keep `Resolve`…`Write` (strict-mode
  ReferenceError and sloppy implicit globals unchanged).
- *Shadowing.* The by-name walk that fills a cache is `get_variable`'s; the
  cached path reads the same slot.
- *Suspension.* Generators and async functions resume with the same `$scope`
  chain; the cache lives in the bytecode, not in the frame.
- *Tier-up* compiles from source, so promoted bodies are unaffected.
- `typeof name`, `delete name`, `with`, direct eval, eval code, the
  streaming emitter's statement lists and hoisted function declarations at
  entry keep their by-name opcodes. `FERROSCRIPT_TIER0_CACHED_NAMES=0`
  emits none of the new opcodes.

Regression: `tests/js/tier0-cached-names.js` (for-let closures, TDZ through
a cached site on alternate calls, const and TDZ writes, shared captures,
closures outliving their scope, generator and async captures across
suspension, shadowing at four depths and in catch, globals redefined,
deleted, turned into getters and created implicitly after sites cached them,
a global function redeclared by a second script).

## Tiered: captures from creation-plan parents

A promoted body reads a capture from its interpreted parent's Scope slot
only when `CaptureSlots` (src/tier0/direct.rs) knows the parent's layout
exactly; a parent prepared as a creation plan (deferred, emitted at first
call) was excluded because plans record no lexical environments, and an
earlier attempt that assumed none read the wrong slot for a closure created
in a `for (let …)` loop. Now `CreationPlan::from_scopes` records `flat`:
true when the body's first-call emission opens no lexical environment
around any child: simple parameters, and no block-level or loop-head
`let`/`const`, class, catch parameter or function declaration below the top
level (body-level `let`/`const` and function declarations are bindings of
the plan's own Scope). A preparsed body is a synthetic fragment in which the
preparser keeps each lexical region that holds a child as a block and drops
its declarations, so there any block counts as an environment. For a flat
plan every child is created with no environments, in the Scope the plan lays
out, and `ParentLayout::of_plan` resolves captures there; a plan that is not
flat keeps the by-name read.

The plan oracle test (`packed_creation_plan_matches_syntax_plan`) now also
emits each flat plan's full first-call body and checks that no child it
creates is inside an environment and that its Scope keys are the plan's, in
order. Regression: `tests/js/tier0-plan-capture-slots.js` (flat parents with
body-level `let`/`const`, closures in `for (let …)`, `for-in`/`for-of`
`const` heads, blocks, catch, class, switch, labelled and `finally` blocks,
and a loop variable shadowing a parameter of the same name), run promoted at
thresholds 1, 2 and 50 and in the corpus at 2.

Placed capture keys (`FERROSCRIPT_LAZY_STATS=1`, tiered): app-vdom 71 →
107 of 132, app-number 16 → 18 of 18, app-objects 29 → 32 of 32, app-mapset
32 → 45 of 45, tooling-acorn 354 → 370 of 370, page.js 19,282 → 22,616 of
23,260.

## Results (interpreter and tiered changes)

Instructions:u, n − 0, against `5cc02baa`; `3510cb98` is the cached sites,
`05fa52e4` adds flat plans (only tiered modes change). Digests unchanged
everywhere. Tiered runs use `FERROSCRIPT_TIER_DETERMINISTIC=1`.

| workload | interpreter | tiered (default) | tiered (threshold 10000) | native |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 28.151 → 21.953 G (−22.0%) | 13.137 → 12.792 G (−2.6%) | 13.384 → 13.031 G (−2.6%) | 0.0% |
| app-classes | 31.897 → 25.660 G (−19.6%) | 15.585 → 15.253 G (−2.1%) | 16.013 → 15.561 G (−2.8%) | 0.0% |
| app-mapset | 32.834 → 24.880 G (−24.2%) | 14.775 → 14.002 G (−5.2%) | 14.663 → 13.863 G (−5.5%) | 0.0% |
| tooling-acorn | 33.854 → 31.754 G (−6.2%) | 23.091 → 22.861 G (−1.0%) | 20.468 → 20.011 G (−2.2%) | 0.0% |
| app-number | 48.710 → 42.059 G (−13.7%) | 20.165 → 19.191 G (−4.8%) | 20.693 → 19.411 G (−6.2%) | 0.0% |
| app-templating | 21.408 → 18.452 G (−13.8%) | 13.711 → 13.559 G (−1.1%) | 14.205 → 13.883 G (−2.3%) | 0.0% |
| app-vdom | 36.245 → 32.711 G (−9.8%) | 14.048 → 13.201 G (−6.0%) | 14.546 → 13.529 G (−7.0%) | 0.0% |
| zoo-richards | 28.063 → 28.078 G (+0.05%) | 9.812 → 9.812 G (0.0%) | 9.805 → 9.806 G (0.0%) | 0.0% |
| zoo-deltablue | 34.185 → 34.184 G (0.0%) | 14.572 → 14.574 G (0.0%) | 14.939 → 14.965 G (+0.2%) | 0.0% |

Of the tiered gains, flat plans alone (`3510cb98` → `05fa52e4`): app-vdom
−5.7%, app-number −2.0%, app-classes −0.9%, others under 0.3%.

**Opcodes present but unused** (`FERROSCRIPT_TIER0_CACHED_NAMES=0` on the
final binary against `5cc02baa`, interpreter only): zoo-richards −0.18%,
app-classes −0.14%, zoo-deltablue −0.08%; the loop did not get slower.
zoo-richards with the opcodes in use is +0.24% against them unused: its
variable reads are all globals, which now take a call into
`fs_tier0_read_cached` before `get_variable(global_scope)`.

**Per-access cost**, interpreter, instructions (micro-loops as above; the
interpreter baseline is a register read):

| kind | before | after | node --jitless | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| capture, 1 hop | 279 | 86 | 3 | 2 |
| own binding of an own-Scope function | 255+ | 86 | 1 | 0 |
| top-level `var` from a function | 652 | 92 | 3 | 2 |
| builtin global (`Math`) | 584 | 92 | 23 | 57 |
| top-level `let` from a function | 520 | 182 | 6 | 5 |
| own binding of a function with direct eval | 255 | 255 | 20 | 0 |

The remaining 86 are the handler's call, the cache word, the walk, the key
and size checks and the uninitialized-marker test; a register read costs
none of them. Native and tiered per-access costs are unchanged (captures
2–3, globals 9–10).

**Sites** (opcodes emitted, interpreter run, everything emitted including
first-call bodies): app-objects 275 `ReadCached`, 70 `WriteCached` against
0 `Read`, 6 `Resolve`/`Write`, 18 `WriteVar`, 5 `TypeofName`;
tooling-acorn 1,152 / 123 / 2 `InitCached` against 9 `Read`, 1
`Resolve`/`Write`, 54 `WriteVar`, 10 `TypeofName`; page.js 15,204 / 1,676 /
1,229 against 3,603 `Read`, 4,392 `Resolve`/`Write`, 2,206 `WriteVar`, 11
`InitLexical`, 53 `TypeofName`. What stays by name: the streaming emitter's
script-level statement lists (most of the page's `Read` and
`Resolve`/`Write`), assignments to globals and unresolved names, hoisted
function declarations at entry (`WriteVar`), `typeof name`, `delete name`,
and everything in functions with direct eval or `with` and in eval code. In
a profile of the interpreter-only runs the by-name helpers are 0.03–1.0%
(app-number 1.0%: global writes and `fs_global_get`; app-vdom 0.9%:
declarations at function entry; app-classes 0.8%: private names and
references); the cached helpers themselves are 1.6–5.3%.

**page.js** (`run --tiered`, deterministic, minimum of three): cached
346.0 M → 344.2 M instructions; cold (`unit-*` deleted) 1,163.7 M →
1,163.6 M with the cached sites, 1,166.0 M (+0.2%) with flat plans
(`CaptureSlots` places 3,334 more keys). Bytecode at preparation: 3,126,504
→ 3,186,416 header/bytecode bytes (+1.9%; reads are 9 bytes instead of 5).
Peak RssAnon: page.js 36.0–36.6 MB before and after (bimodal run to run,
±1.7 MB, no difference visible); app-objects interpreter-only 12,152–12,160
→ 12,176–12,204 KiB (+0.2%). Cache words are written into the bytecode, so
a page holding an executed site becomes private (file-backed → anonymous)
when its first cache is filled; on these runs that was not measurable.

## What remains by name, and why

- **Interpreter, global reads**: cached as "global" and read through the
  runtime's global read cache (92 instructions), since a global binding can
  change shape (redeclaration, deletion, accessors) and the epoch-validated
  record lives in the runtime; a site-level global record (like native
  `fs_global_read_N`) would bring this near the capture cost.
- **Interpreter, the cached path itself** (86 over a register): inlining the
  hops-0 case into the loop handler would remove the call, at the risk the
  loop's sensitivity to new handler code poses; not tried.
- **Tiered, global reads in promoted bodies**: tier-up batches without a
  global-names set read builtins with `get_variable` from the closure scope
  (app-number `Math.imul` in the prelude's `Math.random`, app-objects
  `deepEqual`): 2.6–4.8% of tiered app-number, app-objects and app-mapset.
  `units.rs` passes outer names only when the script's `nested` flag is set.
- **Tiered, captures not placed**: 25 of app-vdom's 132 keys (plans that are
  not flat, and other excluded parents).
- **Function entry**: an own-Scope function declares each binding by name
  (`fs_tier0_init` → `fs_declare_binding_shared`, 0.6% of interpreted
  app-vdom); the layout is static, so it could be filled like a lexical
  environment.

# Static scope layouts for interpreted variable access

From `c5799739` (the cached sites above, merged with main). A cached read
still costs 86–92 instructions over a register read; node `--jitless` (3)
and QuickJS (2) resolve a captured variable to (depth, slot) at compile
time and validate nothing at run time.

## Which Scope layouts are compile-time facts

Interpreted Scopes are dense `[metadata, value]` arrays. Who fixes each
kind's set and order of bindings, and what can change it at run time:

| Scope | layout fixed by | static? | what breaks it |
| --- | --- | --- | --- |
| function's own Scope (`own_scope`: closures, `let`/`const`/class, catch, observed `arguments`) | the emitter's `scope_keys` (parameters, root function declarations, hoisted vars, body-level lexicals), declared in that order by `fs_tier0_init`, then an implicit `arguments` | yes, once emission ends | direct eval (sloppy `var`s appended: excluded); a name twice in `scope_keys` (the runtime keeps one entry, so later slots shift: such functions are excluded); non-simple parameters, whose var and parameter Scopes the emitter re-splits after emitting the body (excluded) |
| block / loop / switch lexical environment, catch parameter, class scope, Annex B block function | the layout table (`EnterScope`, slot 0 = layout, bindings from slot 1); created only where the emitter decided at emission | yes | nothing: `CloneScope` (per-iteration `for (let …)` copies) keeps the layout; a class's private environment appends only an internal key after the bindings |
| named function expression's Scope | the creation recipe (`$new_scope` + `declare_variable(name, 17)`): one binding, slot 0 | yes | — |
| parameter Scope of non-simple parameters (`ParameterBodyScope`) | emitter, but re-split after emission | not modelled | excluded with the function |
| script top level (global Scope, global object) | run time: global `var`/function are global-object properties; later scripts, `globalThis` writes, `delete`, accessors change it | no | by design: globals go through the runtime's epoch-validated global records |
| eval code; anything in or under a function with direct eval or `with` | run time | no | by-name path kept |
| deferred body (first-call emission) | its own Scopes as above, fixed when it is emitted; its *parents'* layouts are not visible to it (it is parsed alone) | own: yes; captures: only from recorded parent layouts | — |
| creation-plan parent | the plan's binding list (`CreationPlan::scope_layout`), which equals its first-call emission's `scope_keys` (checked by the plan oracle) | own Scope yes; its lexical environments only when the plan is flat | non-flat plans record no environments |
| generator / async frame | same Scopes; resumption restores `$scope` | yes | — |

"Declarations at entry by name" (`fs_tier0_init` → `fs_declare_binding`)
append in `scope_keys` order and never reorder, so they do not make the
layout dynamic; they only cost time (see below). Sloppy-mode function
declarations in blocks are a block binding plus a var-scoped copy that is
already in `scope_keys`; `var` hoisted through blocks is a `scope_keys`
entry; per-iteration copies keep their layout. So every layout is static
except the global Scope and Scopes that eval or `with` can reach.

## What a site knows, and where layouts are recorded

- **Own bindings** of a function with its own Scope: the emitter knows its
  open environments (`Emitter::environments`) and, once emission ends, its
  `scope_keys`. A read of a lexical binding is `hops` = environments opened
  after it, slot = its layout position + 1; a read of a function-level
  binding uses `$function_scope` directly at its `scope_keys` position.
  Nothing has to be stored.
- **Captures** (names the function does not declare): the parent's layout
  is needed. It is already computed at preparation by `CaptureSlots`
  (src/tier0/direct.rs), the single source of truth promoted native code
  uses, and stored per function in the prepared program's free-name table
  (`lazy::Placed`: depth from the function's `$parentScope`, slot, flags,
  TDZ bit) for every non-global capture whose interpreted parents' layouts
  are exact (full bodies, flat creation plans). The interpreter reuses it:
  a capture site records how many Scopes its own function adds above the
  closure's Scope at that point (`own_hops` = open environments + 1 for an
  own Scope), and when the body is placed at first call
  (`tier0::deferred::place`, called from `dynamic.rs` with the function's
  free table) a site whose name is placed in a slot becomes static with
  `hops = own_hops + depth`. Nothing new is stored in the prepared program;
  each deferred body keeps a small list of its capture sites (offset, name,
  own_hops) until it is placed. Eagerly emitted bodies are placed by a
  different path that does not see free tables; their capture sites stay
  cached (eager bodies are mostly run-once roots and invoked IIFEs).
- **Globals**: stay on the cached path (−1), which reads the runtime's
  global read cache.

So the flat-plan rule is kept, not retired: it is how `CaptureSlots`
knows a plan parent's layout, and both tiers now read it.

## The static opcodes

`ReadSlot` and `WriteSlot` have the cached sites' 9-byte form: the name
(for the TDZ error and the fallback), then `hops` (u16; 0xFFFF means
`$function_scope`) and `slot` (u16). A read walks `hops` parents, loads the
slot, and only tests for the uninitialized marker (taking the by-name path,
which throws, when it is found); a write tests the marker and stores.
Constants (and a sloppy function's own name, flags bit 0) are never
written statically. No key comparison, no range test (the layout is exact,
and an out-of-range slot would trap rather than read another binding).
Because the form matches `ReadCached`/`WriteCached`, a site the emitter
cannot finish (a function whose `scope_keys` turn out to repeat a name)
falls back by rewriting one opcode byte and zeroing the operand.

## Results (static slots)

Commits: `bba91919` (static sites through helpers), `d5bf113d` (the
function's own Scope inside the loop), `6c824710` (plan parameter positions),
`11e31859` (classification without scope walks). Instructions:u, n − 0,
against `c5799739`; digests unchanged; tiered runs deterministic.

| workload | interpreter | tiered | tiered 10000 | native |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 21.953 → 20.800 G (−5.3%) | −0.6% | −0.6% | 0.0% |
| app-classes | 25.621 → 24.899 G (−2.8%) | −0.2% | −0.2% | 0.0% |
| app-mapset | 24.858 → 23.535 G (−5.3%) | −0.9% | −1.0% | 0.0% |
| tooling-acorn | 31.754 → 31.647 G (−0.3%) | 0.0% | −0.1% | 0.0% |
| app-number | 42.073 → 42.103 G (+0.1%) | 0.0% | 0.0% | 0.0% |
| app-templating | 18.366 → 18.235 G (−0.7%) | −0.1% | −0.2% | 0.0% |
| app-vdom | 32.702 → 32.626 G (−0.2%) | 0.0% | −0.1% | 0.0% |
| zoo-richards | 28.078 → 28.130 G (+0.2%) | 0.0% | 0.0% | 0.0% |
| zoo-deltablue | 34.184 → 34.219 G (+0.1%) | 0.0% | 0.0% | 0.0% |

**Handlers present but unused** (`FERROSCRIPT_TIER0_STATIC_SLOTS=0`,
interpreter only, against `c5799739`): zoo-richards +0.18%, app-classes
+0.15%, zoo-deltablue +0.10%. Richards and deltablue have no static sites,
so their +0.1–0.2% with the feature on is this cost.

**Per-access cost**, interpreter, instructions over a register read
(micro-loops as before; node `--jitless` / QuickJS-NG over a local):

| kind | cached (`c5799739`) | static | node | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| own binding of an own-Scope function (`$function_scope`, in the loop) | 86 | 24 | 1 | 0 |
| capture, 1 hop (helper) | 86 | 56 | 3 | 2 |
| top-level `var` / builtin global (cached −1) | 91 | 91 | 3 / 23 | 2 / 57 |
| top-level `let` | 181 | 181 | 6 | 5 |

The in-loop read is: load the slot index, `$function_scope.entries`, the
bounds-checked array load, the marker test, plus dispatch; the register
read it is compared with is a table load. The helper read adds a call, the
hop walk and the operand decode.

**Coverage.** Sites (opcodes after emission and first-call placement,
interpreter-only run of each input):

| input | static, in the loop (own function Scope) | static, helper (lexical `hops` up, or capture) | cached | by name (`Read`, `Resolve`…`Write`, `WriteVar`, `InitLexical`, `typeof`) |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 232 | 55 | 58 | 29 |
| app-classes | 237 | 29 | 134 | 44 |
| app-mapset | 299 | 86 | 65 | 33 |
| tooling-acorn | 711 | 477 | 89 | 74 |
| page.js | 6,187 | 1,005 | 10,917 | 10,265 |

(Most of the page's by-name sites are in its script-level statement lists,
which the streaming emitter keeps by name.) Dynamic executions were not counted
directly (inserting counting jumps changed the code they counted);
estimated from the instruction differences with each part switched off
and the micro-loop savings per access (62 own, 30 capture): app-objects
about 17.6 M static own and 3.0 M static capture accesses against about
1.6 M cached (globals); app-classes 12.3 M / 0.4 M / 3.5 M; app-mapset
19.2 M / 6.1 M / 0.8 M; tooling-acorn 0.1 M / 5.6 M / 1.5 M. On the page the
interpreter runs each body about once: its gain is not in executions.

**page.js** (`run --tiered`, deterministic, minimum of five): cold
1,166.1 M → 1,169.2 M instructions (+0.27%: site classification, slot
finishing and first-call placement lookups; +0.74% before `11e31859`);
cached 344.4 M → 344.8 M (+0.12%). Bytecode 3,186,416 bytes before and
after (the static opcodes have the cached sites' length); cache directory
23,652,943 → 23,658,466 bytes. Nothing new is stored in the prepared
program: captures use the existing free-name tables, and each Body holds a
list of its capture sites until it is placed.

**Peak RssAnon**: app-objects interpreter-only 12,172–12,192 → 12,200–12,216
KiB (+0.2%); page.js 36.2–36.9 MB → 35.4–35.5 MB (run-to-run swings of
±1.7 MB, so no effect is visible).

## What remains, and what did not work

- **Captures in eagerly emitted bodies** stay cached: those bodies are
  placed by `place_inner`, which does not see the free-name tables. Most
  hot interpreted bodies are first-call (deferred) bodies, which are.
- **Lexical bindings `hops` up and captures** go through the helper (56):
  an in-loop zero-hop `$scope` case and a one-hop case would trade more
  loop code for them.
- **Globals** stay on the cached path (91). A per-site record (native
  `fs_global_read_N` pays 9–10) needs GC-reference storage per site, which
  bytecode in linear memory cannot hold; not built.
- **Builtin reads in promoted bodies** (2.6–4.8% of tiered app-number,
  app-objects, app-mapset): the cause is that `units.rs` resolves each of a
  function's free-name keys to text through the linked-unit name table
  only; a capture whose name is in the program's own data prefix (the
  prelude's `seed`, for example) is not found there, `outer_names` becomes
  `None`, and the whole function loses global resolution, so even `Math`
  is read with `get_variable`. Not fixed: the name text has to come from
  the static name table, which the compiler thread does not hold.
- **Dynamic counts by inserted jumps**: abandoned (above).
- Function entry still declares each binding by name (`fs_tier0_init`).

# Tier-up bodies: spelling free names on the compiler thread

From `91d7229f`. Promoted (tier-up) bodies read builtins such as `Math` with
`get_variable` in app-number, app-objects and app-mapset: 3.7%, 5.3% and
3.8% of their tiered instructions.

## Cause

`compile_lazy_unit` (src/units.rs) translates each body of a tier-up batch
with `oxc_native::translate`, passing `outer_names`: the spellings of the
body's free-name table (the names its interpreted parents bind, keyed by
canonical name offset). `translate` resolves every reference that is
neither bound in the body nor in that list from the global environment
(`fs_global_get` and the per-name global records), and resolves nothing
globally when the list is `None`. The list was built with `store_name`,
which looks keys up in the request's linked-unit names only, and
`collect::<Option<Vec<_>>>()` turned one miss into `None`. The misses were
names the program shares with the runtime's own JavaScript, whose canonical
key is the runtime's: `s` in the prelude's `makeRng` closure (app-number's
`Math.imul` caller), `DAY` in app-number's date code, and so on. Those keys
are in the name layers the compiling thread already holds
(`module.shared_data_offsets`, the runtime baseline's names), just not in
the request's.

## Change

`bb40f9ba`: `compile_lazy_unit` spells each key from the request's names,
then from the held layers (`held_name`, which takes a spelling only when
exactly one layer entry has that key). A key neither spells no longer
disables the body: `OuterNames` carries it as unresolved, and `translate`
keeps on the by-name path only the body's unresolved references whose
canonical key is that key or that have no canonical key (`unspelled`); the
rest still resolve globally. Functions touched: `units::compile_lazy_unit`
(building `outer_names`, a stats counter), new `units::held_name`,
`oxc_native::translate` (signature: `OuterNames` instead of `Vec<String>`;
the `unspelled` set), new `oxc_native::OuterNames`. Nothing new crosses to
the compiler thread: the held layers are the runtime baseline it already
forks for every batch, so there is no per-script or page cost in memory.
The batch's code now depends on the runtime's names, which are part of the
runtime identity it is already compiled against; lazy identity tag
`tierup-held-free-names-v1`.

`FERROSCRIPT_OXC_NATIVE_STATS=1` now reports per batch
`global-resolution complete= linked-only= partial= none=`.

## Resolution counts (tier-up bodies, tiered, deterministic)

| input | before (linked names only) | after (complete) | partial | none |
| --- | ---: | ---: | ---: | ---: |
| app-number | 12 of 15 | 15 | 0 | 0 |
| app-objects | 16 of 21 | 21 | 0 | 0 |
| app-mapset | 22 of 27 | 27 | 0 | 0 |
| app-vdom | 26 of 38 | 38 | 0 | 0 |
| tooling-acorn | 141 of 144 | 144 | 0 | 0 |
| page.js | 1 of 1 | 1 | 0 | 0 |

`get_variable` + `get_variable_slow` in tiered profiles (inclusive):
app-number 3.65% → 0.0%, app-objects 5.26% → 0.0%, app-mapset 3.81% →
0.0%, app-vdom 1.08% → 1.14% (its remaining reads are captures whose
parents' layouts are not recorded), tooling-acorn under 0.1% both.

## The `nested` flag

`ProgramScript::nested` is the direct preparation's `global_names`: false
when any scope of the script has a direct eval or is inside `with`. Then no
function of the script gets a free-name table and none resolves globals.
That is a deliberate whole-script fallback (an eval anywhere can only
change the environments of its own function and those inside it, so a
per-function rule would be sound, but it needs free-name tables computed
for dynamic scripts too). No workload and not the page hits it (`none=0`
everywhere); eval code itself is excluded on purpose. Not changed.

## Results

Instructions:u, n − 0, against `91d7229f`, deterministic tiering:

| workload | tiered | tiered 10000 |
| --- | ---: | ---: |
| app-number | 19.187 → 18.564 G (−3.2%) | 19.398 → 18.816 G (−3.0%) |
| app-objects | 12.717 → 12.008 G (−5.6%) | 12.953 → 12.252 G (−5.4%) |
| app-mapset | 13.844 → 13.430 G (−3.0%) | 13.704 → 13.299 G (−3.0%) |
| app-classes | 15.101 → 15.080 G (−0.1%) | 15.424 → 15.412 G (−0.1%) |
| app-vdom | 13.188 → 13.120 G (−0.5%) | 13.502 → 13.445 G (−0.4%) |
| app-templating | 13.431 → 13.224 G (−1.5%) | 13.751 → 13.559 G (−1.4%) |
| tooling-acorn | 22.852 → 22.857 G (0.0%) | 19.983 → 19.985 G (0.0%) |
| zoo-richards | 9.813 → 9.813 G (0.0%) | 9.807 → 9.807 G (0.0%) |
| zoo-deltablue | 14.575 → 14.573 G (0.0%) | 14.969 → 14.971 G (0.0%) |

Controls: native and interpreter-only app-objects and app-mapset are
unchanged (±0.03%); app-number is +21.5 M instructions in both (+0.15% and
+0.05%), identically and reproducibly. The runtime's Wasm and native code
are byte-identical between the two builds, so this is host code: app-number
is the one workload dominated by host math functions (`musl_math`), whose
machine code moves with any change to the crate (`c5799739` measured the
same 14.446 G as this build, `91d7229f` 14.424 G).

Tier-up code (all batches of one run): app-number 200 → 214 functions,
Wasm 119,394 → 122,424 bytes (+2.5%), native 30,418 → 31,425 bytes (+3.3%):
global reads add the per-name record readers; tooling-acorn identical
(845,375 Wasm, 160,956 native).

page.js (`run --tiered`, deterministic, minimum of five): cold 1,169.5 M →
1,171.7 M instructions (+0.19%; reproducible in the minimum, while the page
tiers up a single body whose resolution is unchanged, so this is also
likely host-code placement); cached 345.2 M → 344.8 M (within its ±5 M
run-to-run split). Peak RssAnon on the page 36.7–36.9 MB before and after.

## What remains by name in promoted code

- References to names the body's parents bind whose layout is not
  recorded (non-flat plans, eager parents of other kinds): read with
  `get_variable` from the closure scope, starting at the right depth.
- Bodies of scripts with a direct eval or `with` anywhere (above).
- A free-name key no held layer spells (none on these inputs): only its
  possible references.

# Capture reads under an enclosing direct eval

From `907178f0`. A closure inside a function with a direct eval kept reading
what its capture site found the first time it ran, after the eval declared
the name in the enclosing function:

```js
var dynamicOuter = 10;
function sometimes(doEval) {
  var g = function () { return dynamicOuter; };
  if (doEval) eval('var dynamicOuter = 23');
  return g();
}
// node: 10,23,10,23; before the fix, tiered scripts: 10,10,10,10
```

## Cause

The cached variable sites (`3510cb98`). `cached_names` (src/tier0.rs)
refuses caching when the function or an enclosing one has a direct eval or
`with`, by walking the function catalog's scope chain. A first-call
(deferred) body is emitted by `tier0::deferred::emit_inner`, which parses
the function's text alone: its catalog has no enclosing functions, so the
walk found none, `g`'s read of `dynamicOuter` became a `ReadCached`, and its
first execution filled the cache with whatever it found then: the global
(`−1`), a slot, or, for a name not yet declared, `−1` before the
ReferenceError. The eval's `var` later appears in `sometimes`' Scope, above
the cached hit and below the global, where no cache check can see it.
Eagerly emitted bodies see their parents and were correct; so were own
bindings (no enclosing eval can declare a name nearer than a function's own
Scopes), static capture placement and `CaptureSlots` (both need free-name
tables, which only scripts with no eval or `with` anywhere get), tier-up
global resolution (the `nested` flag), and every native analysis
(`bindings.rs` and `environments.rs` make a function with a direct eval
opaque, and its children's outer references `Dynamic`).

Affected before the fix: `run --tiered` at every threshold (1, 2, 1000,
10000, inf, with and without `FERROSCRIPT_TIER_DETERMINISTIC=1`) for script
code, and also plain `run` for code compiled at run time (the Function
constructor, eval), whose functions take the same first-call emission. The
shape needs the capture site to run before the eval declares the name, or
on a call that skips the eval: the example in the eval-path notes, where the
closure first runs after the eval, gave the right answer at `907178f0`.

## Change

`e2aaece1`: the prepared descriptor records, per function, whether an
enclosing function has a direct eval or an enclosing function or the script
has `with` (`lazy::Function::dynamic_scope`, flag bit 7; computed in one
pass by `tier0::direct::dynamic_enclosing`). A script-level direct eval does
not count: it declares globals, which cached global reads look up every
time. `dynamic::emit_tier0` passes it to `deferred::cached` (which keys its
body cache on it) and on to `emit_inner`, which sets
`FunctionCatalog::dynamic_enclosing`; `Emitter::read_name` then emits that
body's capture reads as by-name `Read`. Own bindings keep their static and
cached sites. Functions touched: `lazy::Function` (field; encode and both
decoders), `tier0::direct::emit` (descriptor), new
`tier0::direct::dynamic_enclosing`, `tier0::deferred::{emit,
emit_with_checks, emit_inner, cached}` (the flag), `dynamic::emit_tier0`
(passes it), `tier0::Emitter::read_name`, and the field
`FunctionCatalog::dynamic_enclosing`. Lazy identity tag
`tier0-dynamic-enclosing-captures-v1`.

Functions reclassified: octane-typescript 2 of 1,753; none in any other
workload of the shared bench set (55 inputs) or the page (15,518).

## Variants

Script form (`run --tiered`, all thresholds; plain `run` was right) and
Function-constructor form (`tests/js/tier0-eval-dynamic-captures.js`, plain
`run` and `run --tiered`):

| case | node | before | after |
| --- | --- | --- | --- |
| closure made before the eval, first read after it; after; arrow; hoisted declaration; two levels down; eval in a block; eval adding a function; shadowing a global `let`; shadowing `Math`; shadowing an enclosing function's variable | the eval's binding | right | right |
| name absent, then declared by the eval | ReferenceError/defined | ReferenceError/ReferenceError | right |
| read before the eval and after | 10/24 | 10/10 | right |
| eval declares, `delete`, read again (repeated calls) | 22/10 | 10/10 from the second call | right |
| eval on some calls only | 10,23,10,23 | 10,10,10,10 | right |
| generator: read, yield, eval, read | 10/20 | 10/10 | right |
| async: read, await, eval, read | 10/21 | 10/10 | right |
| `with`: object gains the property later (one level, nested) | 10/prop | right | right |
| strict caller; strict eval code | 10 | right | right |
| indirect eval | 10:number | right | right |

The regression's cases are Function-constructor bodies, so the direct evals
are real in the linked runs and the whole-module harness (no dynamic
compiler) prints the same line. `tier0_js_corpus` (both variants, at inf
and 2) and `tier0_independent_js_corpus` execute every case. Before the fix
the file fails in `tier0_js_corpus` at inf (one of its two variants) and in
`tier0_independent_js_corpus`; at threshold 2 the closures are promoted
before the stale caches matter, so that run passes either way.

## Controls

Instructions:u, n − 0, `907178f0` → `e2aaece1`: tiered (deterministic) and
interpreter-only app-objects, app-mapset, tooling-acorn and zoo-richards all
within ±0.001%, digests unchanged. page.js (`run --tiered`, deterministic,
minimum of five): cold 1,076.88 M → 1,077.66 M (+0.07%), cached 244.17 M →
244.21 M (+0.02%).

## Audited for the same mistake

Every place that decides "this name is the global" or "this capture is at
slot N": the interpreter's cached sites (fixed), static own slots (not
affected), first-call capture placement and `CaptureSlots` (gated on
free-name tables, absent in any script with eval or `with`),
`ParentLayout::of_body` (refuses parents with dynamic bindings), the
streaming emitter (never caches), creation plans and flat plans (only read
through `CaptureSlots`), tier-up `outer_names` and the `nested` flag (whole
script), `translate`'s own `scope.dynamic` test, global records in units
(only on `fs_global_get` sites, which need the nested-name set), native
`resolves_globally`/`global_names::nested_bindings` (none for a script with
eval or `with`), `bindings.rs`/`environments.rs` (direct eval: opaque;
children `Dynamic`), deferral itself (`in_with` functions are never
deferred), and the eval direct path (falls back on any dynamic scope).
