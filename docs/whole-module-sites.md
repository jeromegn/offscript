# Variable sites of whole-program module graphs

`module_bundle::compile_whole` (`offscript compile`, `compile --runtime http`
and `serve` on an ES module graph) lowers every module of the graph into one
translator. Each module now gets what a separately compiled module unit gets
(`src/module_sites.rs`), plus reads that the closed graph lets it keep.

## Per-module namespaces

Module keys are names, so minified packages that each declare `n`, `l`, `t`
share keys. A module's private bindings (`module_sites::private_var`) and
cached constants now use globals named for the module's index
(`$fs_module_var_m{index}_{key}`, `$fs_module_constant_m{index}_{key}`), and
`compile_whole` clears `WasmTranslator::module_vars` and `module_constants`
between modules. Before this, two modules with a private `let n` shared one
cached copy, so one module could read the other's value.

## Placement

`module_bundle::place_sites` runs from `backend::finish_partition` right after
the property read sites, which is where units place theirs: after the binding
and numeric passes and before call lowering moves function bodies. Each
module's name-keyed reads, resolutions and writes get 4-byte cells after the
data (`module_sites::place_names`). They take the cached entries in place of
`get_variable`'s scope walk and name hashing.

## Kept values

`oxc_module::translate` reports each module's `ModuleFacts`: static requests,
exports, imports and how stable each top-level binding is:

- **Constant**: never written and not a `var`. A read keeps the first value
  that is not `undefined`, as units already do.
- **Settled**: written only by the module's own top-level code, outside any
  function or class. Examples are `var l; l = {...}` or `var X = class {}`.
  Once the module has finished evaluating, the value can't change.
- **Mutable**: anything else.

`placements` resolves each import through the graph: local, indirect and
`export *` exports, with a conservative fallback for ambiguous or circular
paths and for requests the bundle's table can't resolve. Namespace bindings
count as constant. An import of a Constant binding keeps its value once a
read succeeds. TDZ errors are thrown and not kept.

Settled bindings depend on a flag, `$fs_module_graph_evaluated`. A graph
without top-level await runs a script after `__es.module_evaluate_entry()`.
That script sets the flag only when the entry's evaluation fulfilled, which
means every module of the entry's static graph has run its top level. Until
the flag is set, Settled reads (imports of them, and the module's own nested
reads) take the full path and keep nothing. A function that runs during a
cycle or during its own module's evaluation therefore sees each value in
turn. Modules that only dynamic `import()` reaches, and graphs with top-level
await, keep no Settled values.

An import or Settled binding is kept only when no other binding of its module
has the same name. That way, every name-keyed read of the key in that module
reads that binding.

Regression coverage: `tests/js/whole-module-sites/` (run by
`module_bundle::tests::whole_programs_place_each_modules_variable_sites`,
together with the Node-verified `tests/js/w5-module-sites-graph`).

## Predicates

`equality::install` now also gives whole programs Object-first truthiness:
`cast_ref_to_i32_bool` returns the same results as before and `logical_not`
calls it directly. `loose_equal` gets a front path for nullish operands,
identical non-Number references, Number pairs, Object pairs and string pairs.
Host HTMLDDA checks are prepended at the entry, ahead of this path, and a
nullish operand against a Function still goes to the portable body.

## Stable reads in linked units

An eager ES module can keep a top-level `var` value after its one direct
initializer runs. This requires a single, unshadowed declaration with no
subsequent assignments, no direct eval, and a simple identifier. A loop
can initialize a `var` repeatedly without a write reference in the
resolver, so only declarations directly in the module body qualify.

The binding stays in its scope for exports and reflection. An early read
of a hoisted binding returns `undefined`, including from a function called
by the initializer. Linked code represents this value with the same null
reference that signifies an empty cache. The next read therefore looks up
the binding again. Unit GC can clear the cache at any time. The cache is a
single reference per eligible name per unit instance. A reference to an
object retains its identity and observes mutations to that object.

Linked code inlines up to 128 constant read checks per unit. The generated
code uses the unit's relocated cell address on a miss and falls back to
the original read helper. Whole-program code keeps its own initialization
marker and does not apply the linked `var` rule.

For the 12-card linked renderer the combined changes reduced instructions
from 1,247,205 to 1,166,525 and cycles from 341,230 to 324,693 per render.
GC allocation remained 74,403 bytes. These are medians of 11 alternating
pairs on CPU 7, using the difference between 2,000 and 16,000 iterations.
A separate split VM run with one worker and 16 connections took 1,410,459
instructions per request, down from 1,487,392. The median of 18 loopback
samples per configuration was 11,523 versus 10,934 requests/s.
