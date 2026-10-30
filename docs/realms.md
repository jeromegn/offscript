# Realms

Status: realm records, realm switching at calls, `$262.createRealm` in the
Test262 executor and the realm-correct built-in behaviors that need no
dynamic code are in. `$262.evalScript`, and functions that other realms
compile at run time (`new other.Function()`, `other.eval`), wait for dynamic
units (agent/runtime-eval, `src/dynamic.rs`), which are not on trunk yet.
Lane: realms. Code: `src/realms.rs`, the realm block after `fs_call_explicit`
in `vendor/jawsm/src/wasm.rs`.

## Requirements

- ECMAScript: every function object has a [[Realm]]; calling a function makes
  its realm the current realm (PrepareForOrdinaryCall, and built-ins run in
  their own realm), so objects and errors a callee creates use the callee's
  intrinsics. GetPrototypeFromConstructor falls back to *newTarget's* realm,
  ArraySpeciesCreate ignores another realm's `%Array%`. The agent shares the
  job queue, the Symbol registry and the well-known symbols across realms.
- A single-realm program must not pay: no extra indirection on property
  access, calls or allocation.
- The browser host (every iframe is a realm; same-origin iframes pass
  objects constantly) needs many realms in one heap as the normal case,
  realm creation cheap enough for every iframe, and an explicit host
  interface for which heap a realm joins.

## Where realms live: one runtime instance per agent cluster

A realm is a record inside the one runtime instance of a Wasmtime `Store`,
not another instance. Separate runtime instances in one store were the
obvious alternative (`docs/runtime-split.md` sketched it) and fail on
agent-wide state, every piece of which is per instance:

- exception tags: a `JSException` thrown by one instance's code is not
  caught by another's handlers;
- linear memory and the name table: property keys are data offsets of
  interned names, and a unit's names are registered with one instance, so
  an object created by one realm would have different keys for the same
  name in another;
- well-known symbols and the `Symbol.for` registry would be per instance,
  which breaks iteration and every symbol-keyed protocol across realms;
- code tables: `Function.func` is an index into the instance's table;
- the job queue, shape transition caches and identity hash counters.

Canonical GC types would let objects flow between instances, but each of
these would need importing and sharing, which is a single instance with
extra steps. So: **one Store, one runtime instance, many realms**. The
Store is the unit of a GC heap, which in the browser maps to the HTML
spec's agent cluster (a group of same-origin windows that can reach each
other's objects synchronously).

## Representation

### Agent and realm state

The runtime reads intrinsics from about 100 Wasm globals
(`global_object_prototype`, `fs_type_error_prototype`, ...), referenced
some 1,100 times in `wasm.rs` alone, plus `global_scope` and `global_this`
(about 500 more), and 500 `create_error` sites. Rewriting those reads to go
through a realm pointer would add a load to allocation paths such as
`create_object` and `new_function`, which every program runs constantly.

Instead the **running realm's state stays in those globals**, and a
`$Realm` record keeps a copy of every per-realm global for the realms that
are not running:

```
struct Realm { tag: i32, values: mut anyref }  // values: (ref $RealmValues)
```

`src/realms.rs` classifies the runtime's mutable globals when the runtime is
built: every reference global is per-realm unless it is agent state (an
explicit list: execution-context state such as `current_function`, the job
queue, the registry and well-known symbols, shape caches, the `[[ErrorData]]`
brand, host bookkeeping, per-site caches of the translator); numeric globals
are agent-wide except the three that describe a realm's global environment
(`fs_global_slot_count`, `fs_global_property_hints`,
`fs_global_lexical_filter`). Today that is 101 reference and 3 numeric
globals. New intrinsic globals become per-realm without any edit. It then
generates the record type `$RealmValues` (one typed, nullable field per
per-realm global, so that copying needs no casts), `fs_realm_save`,
`fs_realm_load`, `fs_realm_reset` (each global's initializer),
`fs_realm_allocate` and `fs_realm_find` (the counterpart of an intrinsic in
another realm), replacing stubs in `wasm.rs`.

A non-running realm's record is always current: `fs_realm_enter` saves the
running realm's globals into its record before loading the target's.

### Function [[Realm]] without a new field

Function objects carry no realm pointer (it would grow every closure).
Two pieces of existing state identify the realm instead:

- **Tag.** `Function.strict` used bits 0..3; bits 8..31 now hold the
  realm's tag, stored by `new_function` from `fs_realm_tag` (a global read in
  place of the constant 0). The first realm's tag is 0; realm *n* has
  `n << 8`, so 16,777,214 realms can be created per store (then
  `RangeError`). The writers of `strict` preserve the tag.
- **Record.** Every function's scope chain ends at its realm's global scope.
  The global scope's parent is an empty sentinel scope whose only entry is
  the `$Realm` record (`fs_realm_link`); `fs_function_own_realm` walks to it.
  Name resolution reaches the sentinel only for unresolvable references,
  and its size is 0, so the lookup fails immediately there. The first realm
  is linked when the second is created.

There is no realm table: a realm stays alive exactly as long as something
reaches one of its functions, objects or its record, and the GC frees it
afterwards (200 realms created and dropped in a loop leave the peak RSS
unchanged).

Functions whose scope is detached (callable proxies, bound functions,
`Proxy.revocable`'s revoker, the internal `Call3` forwarder) have no
[[Realm]] of their own: proxies and bound functions run in the caller's
execution context, as the specification requires ("honoring the Realm of
the current execution context"). The slow path re-tags such a function with
the running realm's tag and calls it without switching.

### Switching realms

All calls of a function object go through `fs_call_explicit` (and its
scalar-argument copy, which `src/call_arguments.rs` now also derives for the
slow path):

```
if fs_realm_count != 0 {
    if ((function.strict ^ fs_realm_tag) & -256) != 0 {
        return fs_call_in_function_realm(function, this, arguments, meta);
    }
}
```

`fs_realm_count` counts realms created after the first. In a module that
cannot create realms (every whole module without a host hook, such as the
CLI's output and the Zoo workloads), `src/realms.rs` makes `fs_realm_count`
and `fs_realm_tag` immutable zeros, which `lookups::specialize_configuration`
folds, and removes every `if fs_realm_count != 0` block from the runtime.
Hot functions are written so that the result is byte-identical to the
code before realms (`fs_function_with_strict`, `fs_binary_prototype`,
`fs_constructor_prototype`, ...): Wasmtime inlines by Wasm body size, a
callee's bytes count against a 2,000-byte budget, and a few extra bytes in
small hot helpers measurably changed which calls of the Zoo workloads were
inlined (splay and raytrace +0.4-0.6% in instructions until they were
removed). The separately compiled runtime and Test262 modules keep the
globals mutable: a single realm then costs one global load and a not-taken
branch per call. With several realms, a same-realm call adds a load, xor,
and and branch. `fs_call_in_function_realm` finds the callee's record,
enters it, calls `fs_call_explicit` again (whose check now passes) and
re-enters the caller's realm on normal and exceptional exits. Calls are the
only switch points: getters, setters, Proxy traps, iterator protocol calls,
promise reactions and generator resumption all call through
`fs_call_explicit`, and direct calls that bypass it (self tail calls) stay
within one function and therefore one realm.

### Creating a realm

`fs_realm_create` (and the JSFunc `fs_create_realm_builtin` that hosts may
bind) materializes the first realm's record on first use, saves the running
realm, allocates a record with the next tag, resets every per-realm global
to its initializer, runs `install_globals` and then the JavaScript preludes
(`fs_realm_prelude`), saves the new realm and re-enters the caller's. It
returns the new realm's global object. Agent state set by the installers is
created once: well-known symbols and the `[[ErrorData]]` brand are only made
when absent. Intrinsic identity caches are disabled while a realm is
partial.

- **Separately compiled runtime.** Its `init` is exactly the preludes, so
  `fs_realm_prelude` calls it again.
- **Whole modules.** `init` runs the preludes and then the program.
  `backend::start_scripts_with_hook` marks the program's start in `init`
  with `if fs_realm_preludes_only { return }`; realm creation runs `init`
  with the flag set. Whole modules get the generated functions only when a
  host hook can create a realm (today: the Test262 instrumentation), so
  ordinary programs keep the stubs. The Test262 executor compiles a batch as
  a whole module when any case cannot be a unit, so this keeps realm tests'
  statuses independent of batch composition.

## Every intrinsic read, by kind

| Kind | Examples | Realm handling |
| --- | --- | --- |
| Allocation with the running realm's prototypes | `create_object`, `create_array`, `new_function`, `create_error`, primitive boxing, iterator and promise objects | Correct by switching: the callee's realm is running. |
| The running realm's global environment | `global_scope`, `global_this`: name resolution, sloppy `this`, global declarations | Same. |
| GetPrototypeFromConstructor fallbacks | `fs_binary_prototype` (Array, String, Boolean, Number, binary data...), `Reflect.construct`, `Array.from`, `Iterator`, `new F()` with a non-object `prototype`, derived constructors' base receiver | `fs_realm_intrinsic_for` / `fs_intrinsic_default_for`: take the same per-realm global of newTarget's realm (`fs_realm_counterpart` maps a value to its slot). These run only when `prototype` is not an object; for a compiled `new`, `fs_constructor_prototype` returns the fallback itself (intrinsic constructors' prototypes are always objects, so every caller wants it). |
| Identity predicates that decide semantics | `fs_is_intrinsic_constructor` (cached in `strict` bits 2..3), `fs_is_error_constructor`, `fs_intrinsic_default_prototype` | Evaluated in the constructor's own realm when it is not the running one. |
| Pristine fast paths | `fs_array_species_is_default`, `global_array_values`, `fs_builtin_apply`, `fs_regexp_exec`, `fs_array_plain_hole_safe` | Compare with the running realm's intrinsics; another realm's objects take the general path, which is correct. `fs_array_indexed_prototype_clean` is agent-wide and cleared when the second realm is created, since a write to another realm's `Array.prototype` would not clear it. |
| ArraySpeciesCreate step 4 | `prepend.js` `arraySpeciesConstructor` | `JAWSM.ArraySpeciesForeignArray(C)`: another realm's `%Array%` becomes undefined. |
| Intrinsics the preludes capture | `prepend.js` `$Array`, collections, Date, promises | Per realm: each realm runs the preludes. |
| Agent-wide by specification | well-known symbols, `Symbol.for`, job queue | Shared. |

Known gaps: template objects are cached per call site, not per realm
(prelude code and a dynamic unit reused across realms would share them);
resuming a generator through another realm's `%GeneratorPrototype%.next`
runs its body in the caller's realm; the GetPrototypeFromConstructor
fallback of constructors implemented in the preludes (Map, Set, WeakMap,
WeakSet, WeakRef, FinalizationRegistry, Date, Promise, DisposableStack) is
`%Object.prototype%`, since no per-realm global holds their prototypes; a
per-realm registry that the preludes fill would fix it. Their Test262 tests
also need `new other.Function()`.

## Cost model

Single realm, per operation:

| Path | Single-realm module | Realm-capable module, one realm |
| --- | --- | --- |
| `fs_call_explicit` | unchanged | `global.get $fs_realm_count`, `br_if` |
| `new_function` | unchanged (`i32.const 0` after folding) | `global.get $fs_realm_tag` |
| closure creation, `new F()`, GetPrototypeFromConstructor fallbacks, identity predicates | unchanged | one gate each |
| `Reflect.construct`, `Array.from` construction, derived-class base receivers, `Iterator` | one more argument on paths that were already cold | the same |

Measured with whole modules (CLI configuration, `perf stat -e
instructions:u`, 20 M iterations of a function containing the loop): a
method call loop took 1,979 instructions per iteration before and 1,980
after, and a `new V(i).x` loop 4,770 and 4,768. Before folding the realm
globals, the same loops paid about 5 instructions per call.

Code: the realm functions add about 4.4 KB (0.3%) to every program, as
dead code in single-realm modules; whole modules without a host hook do not
get the generated record functions (about 3 KB more in the runtime and in
Test262 modules). One new name (`ArraySpeciesForeignArray`) pushed crypto's
name count over a power of two, which doubles its string index (32 KiB,
+2.0% `wasm_bytes`); any next name in any lane would.

Several realms (Test262 executor configuration, which disables Wasmtime
inlining; `perf stat -e instructions:u`):

| Measurement | Instructions |
| --- | ---: |
| `Object.getPrototypeOf(o)` loop iteration, one realm | 6,450 |
| the same with a second realm alive | 7,250 (the extra 800 are the copying collector copying the second realm's live intrinsics; the Wasm code differs by about 30) |
| the same calling the other realm's `getPrototypeOf` | 8,670: a cross-realm call costs about 1,420, two switches of 104 globals each (7,900 when the record was an `anyref` array and loads needed a cast each) |
| creating a realm, then dropping it | 12.9 M (0.6 ms): 60% runtime code (`install_globals` and the preludes), the rest mostly GC |

A live realm's intrinsics occupy roughly 0.3 MB of GC heap (100 live
realms raised the peak RSS by 29 MB).

Both remaining costs have clear next steps. A switch copies every per-realm
global although almost all are written only while a realm is created (a
scan of the runtime found writers outside the installers for 7 of 104):
saving only those would halve a switch, but it needs a sound call-graph
proof, and code compiled later (units) must not write the others. Reading
cold intrinsics through the record instead of globals would leave about ten
globals to load. Realm
creation re-executes the installers and the preludes; creating intrinsics
lazily, or cloning a pristine realm's object graph, would cut it further.

## Hosts

### Test262

`$262.createRealm()` creates a realm, defines `$262` on its global object
and returns it. Edits to the protected adapter, kept minimal:

- `scripts/test262-bootstrap.js`: `$262` is built by `host(global, ...)`
  from the given realm's ArrayBuffer operations (`Reflect.apply` stays the
  first realm's, which keeps the bootstrap visibly free of RegExp use for
  `src/feature_use.rs`); `createRealm` exists when the executor binds
  `__fs_test262_create_realm` (as it binds `__fs_test262_html_dda`, and like
  it audited as harmless in `src/feature_use.rs`), and the new realm's `$262`
  comes from the same function.
- `src/conformance.rs`: `instrument` calls `realms::instrument_test262`,
  which binds the const global in every realm.
- `scripts/test262.py`: the structured executor no longer blocks
  `createRealm`.

`$262.evalScript(source)` will compile the source as a script unit
(ScriptEvaluation: GlobalDeclarationInstantiation against the target
realm's global environment, which persists across scripts) and run its
entry with the target realm entered, through the dynamic-unit compiler of
the running store. The new realm's `$262.evalScript` reaches its realm
through a function captured from it before any test code runs.

### Browser

- **Store per agent cluster.** All same-origin windows that can reach each
  other synchronously share one Store and one runtime instance; each window
  (top-level page or iframe) is a realm in it. Creating an iframe is
  `fs_realm_create` in the parent's Store, never a new Store; the host API
  makes this explicit (`create_realm(store) -> RealmHandle`, where a
  handle roots the realm's record and global object). Cross-origin windows
  live in separate Stores and exchange data only through host-mediated
  messaging (structured clone for `postMessage`), so the design never needs
  a reference from one Store into another.
- **Running scripts in a realm.** A host enters the realm
  (`fs_realm_enter`) around a script unit's entry, which captures
  `global_scope` at entry, and leaves it afterwards; event handlers and
  callbacks are function objects and switch by themselves when called.
- **WindowProxy.** A browsing context's `window` must survive navigation,
  when its realm and global object are replaced. The host would represent
  WindowProxy as an exotic object forwarding to the current global; the
  realm record itself needs nothing for it.
- **Tradeoffs.** The GC heap is shared by the cluster: one window's
  allocation rate drives collections that copy every window's live data
  (with Wasmtime's copying collector, collection work is proportional to
  the whole cluster's live heap; each realm's intrinsics add about 0.3 MB),
  and pauses stop every window of the cluster. Memory cannot be attributed
  or limited per window, and a window cannot be forcibly torn down: closing
  an iframe drops the host's handle, and its realm is freed only when no
  object of the cluster reaches it, as in browsers. Isolation between
  windows is the language's (same-origin windows may share objects by
  design); isolation between clusters is the Store's.

Tests: `realms::tests` runs a script that checks the behaviors above
through the executor's unit and whole-module paths (`cargo test --lib`
runs in the merge gate), and the classification test pins which globals are
per-realm.

## Measurements

Test262 at the realms branch, shipping configuration (selection: every file
using `createRealm` or `evalScript` or tagged `cross-realm`, 214 files, 401
variants):

| Selection | Before | After |
| --- | ---: | ---: |
| All | 4 pass | 182 pass |
| Harness-blocked on `createRealm` | 353 | 0 |

The remaining 219 failures all need dynamic code: `new other.Function()`
(134 variants), `other.eval` (40), `$262.evalScript` (44) and direct `eval`
(1). The same counts hold unoptimized. The stratified sample (559 variants,
502 passes) matches the trunk statuses at `6d231c1`.

Zoo user-space instructions against `6d231c1` (`perf-gate.py`, CPUs 20
and 21): raytrace +0.2%, richards +0.1%, navier-stokes -0.0%, deltablue
-0.2%, splay -0.2%, crypto +0.2%; outputs +0.3% (crypto +2.0%, above).

## Next

- `$262.evalScript`, `new other.Function()` and `other.eval` on dynamic
  units: a script kind of dynamic unit whose entry runs with the target
  realm entered; dynamic functions already take the running realm's global
  scope, which the realm switch provides.
- A per-realm registry of the prelude constructors' default prototypes.
- Cheaper switches and creation (Cost model).
