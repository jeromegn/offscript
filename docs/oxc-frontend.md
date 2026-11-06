# Catalog-owned scope storage (stage 2)

Branch `agent/oxc-frontend`; parent `4d21c7cf`. Stage-1 oxc validation remains
in force. This deliverable removes production Boa reference/escape analysis.

## Ownership and native compatibility

`FunctionCatalog` supplies explicit binding storage, captured implicit arguments,
self-name environment storage, global storage, and dynamic-access requirements.
The native adapter assigns **every** visited binding; it never retains or selects
Boa's escape decision. Legacy layouts are read only for audit diagnostics.

Native preparation now performs these steps:

1. Parse Boa syntax for the lowering AST.
2. Collect its environment shapes and declaration order, without reference walks.
3. Project catalog storage into those native environment cells.
4. Reorder slots and number environments after storage assignment.

The collector and index visitor remain native AST construction machinery in
`vendor/boa-ast/src/scope_analyzer.rs`. They are still needed until stage 3 ports
lowering. `BindingEscapeAnalyzer` is no longer called by production preparation.
Protected `src/conformance.rs` preflight and legacy differential tests still call
Boa's public analyzed parsers; they were intentionally left unchanged.

The catalog path covers serial/parallel scripts, tiered native shells, promotion
wrappers, dynamic scripts/functions/direct eval, modules, selective runtime
preludes and REPL lowering. REPL expression inspection and generated probe syntax
no longer request scope analysis. Module construction now creates the synthetic
`*default*` cell during collection instead of relying on the escape pass.
Context-aware catalog construction replaces validation where those paths need
scope facts; dynamic functions no longer validate the combined source twice.

## Environment categories and the former differences

- Exact semantic binding sets use catalog storage. Ambiguous same-name sets
  conservatively use environment storage if any matching declaration requires it.
- Separate parameter/body copies and TDZ/iteration shapes project the
  same-function name policy when their binding sets are split. Native environment
  identities, copies, creation points and declaration order remain distinct.
- Implicit arguments uses a dedicated capture bit plus dynamic-access policy.
  Its owning native function/parameter environment is explicit: a block-local
  `arguments` cannot supply the implicit object's layout. Ordinary local uses
  remain local. Arguments-only environments avoid temporary matching buffers.
- Named function/class environments and unknown synthetic cells remain
  addressable in Scope storage under the catalog's synthetic-binding policy.
- Static blocks and initializer environments are assigned too; there is no
  missing-current-function escape hatch for synthetic initializer scopes.

The prior **24 differences** are accepted conservative Scope placements:
23 iteration/TDZ or parameter/body-copy visits, plus `within` in nested eval.
Changing storage does not merge their environments or change binding lifetime.
Existing regression files covering these cases were selected at both thresholds;
`oxc-catalog-layouts.js` also covers parameter copies, iteration lifetime, catch
shadowing, recursive self names, mapped/captured arguments, lexical arguments
shadows, default-parameter arguments, class initializers and nested eval.

The prior **5,032 analyzer fallbacks are removed**. The final frontend audit covers
380 files / 5,907,940 bytes (tests/js plus YouTube), 21,172 explicit functions and
74,033 visited native bindings. Unmatched function identities: **0**.

| Assigned ordinary native environment category | Visits | Analyzer fallback |
|---|---:|---:|
| Exact semantic binding set | 17,616 | 0 |
| Arguments-only / no explicit semantic binding set | 5,864 | 0 |
| Split or unmatched semantic binding set | 685 | 0 |

These are current assignment counts, not a partition of the old fallback count;
coverage now includes more synthetic visits. Self-name/global cells use the
explicit synthetic policy outside these ordinary-environment counters.
There are 89 differences against legacy decisions, **all Register to Scope**;
this includes conservative ambiguous/split cases previously left unaudited.
The audit asserts zero unmatched identities and zero retained analyzer layouts.
A unit comparison also proves fresh, unanalyzed ASTs receive the same layouts
as previously analyzed ASTs for its strictness/parameter/shared-end fixture.

## Physical layouts and cost

Bytecode physical ABI layouts remain in `Body`. Moving them is unnecessary for
removing native escape decisions: bytecode's conservative environment ABI and
native storage are separate projections of the catalog's semantic facts.
No serialized unit format or cache identity changed.

The added arguments-capture bit fits the existing **96-byte function record**.
Scope/binding/capture/class records remain 24/20/20/32 bytes. The final audit's
aggregate retained catalog estimate is 6,130,791 bytes, including vector capacity
and approximate hash buckets; this is not peak RSS. Adapter indexes, per-function
name policies and matching buffers die after materialization. ASCII names borrow
existing bytes; there is no per-reference conversion or process cache.

Expected benefit: remove one native reference/escape traversal, and avoid matching
buffer allocations on common arguments-only environments. Remaining costs include
Boa syntax, environment collection/indexing, temporary adapter maps, and extra
Scope storage in ambiguous cases. Promotion wrappers now need context-aware oxc
catalog construction as well as their temporary Boa AST; stage 3 should consume
original engine identities instead. No runtime speed, RSS, instruction-count or
output-size improvement is claimed. Checkpoint measurements belong to lane-check.

## Validation and integration

- Catalog unit tests: 3 passing, including fresh-vs-legacy materialization.
- Native module default-export/capture construction comparison: passing.
- New JS regression: passing with default and unoptimized ordinary-module options.
- Selected existing difference regressions: 34 cases at threshold 2; 38 at inf
  including direct eval. Follow-up arguments/direct-eval selection: 6 cases at
  each threshold, covering the final environment-role fix.
- Test262 threshold 2, `language/function-code` and
  `language/statements/for-of`: 1,722/1,723 in each optimization setting.
  `head-await-using-fresh-binding-per-iteration.js` fails with the existing
  native-lowering resource-declaration rejection. The saved baseline executable
  reproduces that failure and diagnostic.
- `scripts/agents.py check --path .` and whitespace checks pass.

Integrator: run lane-check. Suggested Test262 directories beyond the development
selection: `language/expressions/{function,arrow-function,class}`,
`language/statements/{for-in,try,with}`, and `annexB/language/functions`.

Stage 3 remains the native compiler port: replace Boa syntax and structural
collector/index consumers with oxc AST ranges and engine environment identities;
port jawsm lowering and its helper visitors, selection/bindings/unit consumers;
then remove the compatibility projection, wrappers, legacy preflight/audits and
vendored Boa AST/parser/interner. Exact environment identities can also eliminate
conservative same-name storage without restoring a second escape analyzer.
