# Whole-program calls across ES modules

A module graph compiled as one whole program (`module_bundle::compile_whole`:
`offscript compile`, `offscript serve`, `--link whole`) used to resolve a call
through a name the way a script does: by the function's declared name, across
the whole program. This document covers four changes that make module graphs'
calls direct and inlinable:

- a call resolves its callee's name in its caller's module first, and an
  import binding resolves to the function its exporter defines;
- anonymous functions that a module's top-level code assigns to a binding
  become targets too;
- a call through a module's alias of a static built-in (`var T =
  Array.isArray; T(x)`) takes the built-in's call-site intrinsic;
- tiny leaves inline into callers that are already far past Wasmtime's
  inlining threshold.

Every fast path is guarded as before. A wrong hint costs a failed guard and the
generic call, never a different result.

## Per-module targets (`call_protocol::module_targets`)

`call_protocol::name_targets` maps a name's key (the data offset of its UTF-16
text) to the marked scalar body of the one JS function with that declared
name. A name with two functions anywhere in the program has no target. Minified
packages give their functions one-letter names, and every package reuses them:
in Hono + Zod + Preact + preact-render-to-string, `x`, `k`, `O`, `m`, `y`, `z`,
`_` and others each name a function in two or more modules. Their calls kept
the generic `fs_call_scalar`.

`module_bundle::placements` now also returns `ModuleCalls`:

- `owners`: each function of the program (as `Lowered::functions` lists it,
  plus the typed entries `numeric_locals` adds for it) -> its module;
- `imports`: per module, each import binding's key -> the module defining the
  binding it reads, and that binding's local name there (`resolve`, which
  follows re-exports and `export *`);
- `stable`: per module, the keys of top-level bindings that only top-level
  code writes (`oxc_module::ModuleFacts::top_settled`);
- `aliases`: per module, built-in aliases (below).

`compile_whole` keeps it in a thread-local (`CALLS`) next to `PLACEMENTS`;
`backend::finish_javascript` takes it (`module_bundle::take_calls`) and calls
`call_protocol::mark_modules`, which `mark` and `mark_with_feedback` share
their body with (`mark_inner`). Scripts, runtimes and units pass no
`ModuleCalls` and are unchanged.

`direct_calls` builds, per module:

1. the module's own functions grouped by declared name: a name with one
   marked body in the module is a target (four-slot and eight-slot bodies,
   `module_targets(.., wide)`);
2. its anonymous functions bound by name (`inferred_binding_targets`, below);
3. its imports: an import's key maps to the target its defining module has
   for the binding's local name there (`import { isValidElement as n }`,
   where Preact defines it as `t = function (n) { .. }`).

A call site in a function of module `m` looks up the callee's key in `m`'s
table first, then in the program-wide one. Imports need not be the only
binding of their name in the module (`Import::unique`, which variable sites
require): a parameter `n` that shadows the import gets the same hint, and its
guard fails when it holds another function.

## Anonymous functions assigned at top level

`inferred_binding_targets` took a `const` initializer's NamedEvaluation
(`$fs_set_function_name`, then `$declare_variable` with the const flag). In a
module it now also takes, per module:

- a `var` or `let` declaration of a binding in `ModuleCalls::stable`;
- an assignment `t = function (n) { .. }` (`fs_resolve_binding`, the closure,
  `fs_set_function_name`, `fs_put_binding_reference` of the same key) to such a
  binding.

The module that creates a closure is the one that defines it, so the table is
the defining function's module's. Two different closures for one key in one
module leave that key without a target.

## Built-in aliases (`oxc_module::builtin_aliases`)

Minified code aliases static built-ins at top level: Preact has `var
g = Array.isArray`, preact-render-to-string `var T = Array.isArray`.
`ModuleFacts::aliases` lists the top-level `var`/`let`/`const` declarators
`NAME = Global.method` whose `Global` is an unresolved global, whose binding
has no other declaration and no write, and whose method is in
`oxc_module::BUILTIN_ALIASES` (`Array.isArray`, `String.fromCharCode`, the
`Math` intrinsics, `Object.create`, `Object.defineProperty`).

A `fs_call_scalar` site whose callee local holds such a binding (`CalleeHint`
from the module read), with no feedback, a constant argument count, null
metadata and null unused slots, becomes the call-site intrinsic
`fs_intrinsic_<method>_<n>(callee, this, a0..)` of src/intrinsics.rs. Its
helper runs the built-in's common case when the callee's code is the
built-in's, and otherwise makes exactly the site's original call
(`return_call $fs_call_scalar`), so a shadowing parameter, another realm's
function or a reassigned binding keeps its behavior. `Array.isArray` keeps its
Proxy semantics: a Proxy (and `Array.prototype`) goes to the built-in, which
answers for a Proxy of an array and throws for a revoked one.

## Tiny leaves in large callers (`spec_inline::large_caller`)

`spec_inline` keeps a caller below `MAX_CALLER_INSNS` (450) so it stays under
Wasmtime's inlining sum threshold and keeps its runtime helpers inlined. A
caller of `LARGE_CALLER_MIN_INSNS` (1,200) or more is already past it and has
nothing to lose. Such a caller (up to `LARGE_CALLER_MAX_INSNS`, 8,000) now
also takes leaves of at most `TINY_CALLEE_INSNS` (48) instructions, inside or
outside loops, until inlining has added `LARGE_CALLER_GROWTH` (320)
instructions to it. Medium leaves keep the 450 rule.

The evaluator also lowers pure, non-throwing value predicates:
`fs_loose_nullish` (`x == null`), `fs_typeof_is_object`,
`fs_typeof_is_function`, `fs_typeof_is_undefined`, `is_string` (and their
`fs_local_` copies), and `fs_is_immediate` / `fs_typeof_is` with a constant
kind. Each emits its popped operand's code in order (rule 1 of the evaluator
invariant) and yields an i32.

In a module graph, a direct call in a loop now also checks its target inline
(`inline_target`) instead of calling `fs_direct_target`, as units already
did: the large callers that hold these loops do not get the helper inlined.

## What `LEAF` was not

The leaf budget elision (`LEAF`) was already on for whole programs:
`mark_with_feedback` reads `leaf_budget_elision()` itself, and the fifth
argument of `call_protocol::mark` is `unit_helpers`, not the elision switch.
Before these changes the SSR program below already inlined 30 leaf sites.

## Measurements

Hono 4.13.24 + Zod 3.25.76 + Preact 10.29.8 + preact-render-to-string 6.8.3,
unbundled (40 modules), the 12-card `/ssr?category=compute` page, `/json`
(Zod parse) and `/fixed`. One worker on CPU 0 (`offscript serve --workers
1`), `http-bench` with 4 connections on CPUs 1-2, `perf stat -e
instructions:u` of the server over 6 s, three runs each (spread below 0.05%):

| Route | Before | After | Change |
|---|---:|---:|---:|
| `/ssr?category=compute` | 3,206,520 | 3,145,240 | -1.9% |
| `/json` | 320,840 | 320,860 | 0 |
| `/fixed` | 154,950 | 154,910 | 0 |

The SSR HTML is byte-identical. Calls through aliases of `Array.isArray`
(13 sites) no longer reach `fs_scalar_body_Array_isArray` (0.63% of samples
before), `fs_call_scalar1` fell from 2.07% to 0.69% of samples, Preact's
`isValidElement` inlines into `_renderToString` (2 sites), and the program's
leaf inlines went from 30 to 36. The Wasm grew by 10.4 KB (0.24%, 4,271,176 to
4,281,618 bytes); compile time is unchanged (1.26 s).

The remaining call machinery is under 5% of the SSR instructions. Most of it is
`createElement` (`h`), which reads `arguments` and so keeps the call protocol
(`fs_call_scalar_explicit`, `fs_call_wide_cold`). The page's cost is mostly
string concatenation, truthiness and equality helpers called from
`_renderToString` (5,000 instructions of Wasm, past every inlining threshold),
property misses (`typeof e.peek` on every child vnode) and GC.
