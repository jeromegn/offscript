# Property sites

Lane: performance-8. Named property reads, method reads and stores get a
private 24-byte cell each (`lookups::read_sites`, docs/object-model.md "How
lookups use it"). This note covers where those cells now apply and what they
cache.

## Script units

`lookups::read_sites` ran only in `backend::finish_with_partition`, so whole
modules (the perf gate's Zoo drivers, `ferroscript compile`) had site cells
and script units did not: `ferroscript run script.js`, page scripts, linked
script units and eval code all called `fs_read_named_property`,
`fs_get_call_property` and `set_property_value`, which use the shared
512-entry slot cache, and every inherited read walked the prototype chain.
That is the code Bowser runs and the scoreboard measures (a cached visit).

Units now place their cells too (`lookups::place_read_sites`):

- A static unit (`units::finish_unit`, also page units) places them after its
  data, outside the passive data segment, so the cells cost no bytes in its
  Wasm; its entry zeroes them (`memory.fill`) after copying the data in, and
  the scratch area starts after them. A check that no data is added between
  placing the cells and copying the data guards the layout.
- A dynamic unit (eval, `Function`, linked script units,
  `units::compile_dynamic_unit`) places them after its data as zero bytes of
  the data the host writes into its arena region.
- Typed entries (docs/typescript-hints.md) get cells as in whole modules.

Release builds, user-space instructions per iteration (N iterations minus
zero, the default `run` of a `.js` file, i.e. a unit):

| Workload | Trunk `52b4fc1e` | Units with sites |
| --- | ---: | ---: |
| `tooling-acorn` | 16.53 G | 10.17 G (-38%) |
| `tooling-babel-parser` | 28.41 G | 26.22 G (-7.7%) |
| `app-objects` | 2.613 G | 2.646 G (+1.3%) |
| `micro-props` | 139.8 M | 114.3 M (-18%) |

The whole-module CLI already had the cells, so the perf gate's Zoo counts do
not change.

## Receivers the cells did not serve

A read site's own fast path (`fs_read_named_property_at`) takes plain compact
Objects; everything else went to `fs_read_named_property_miss`, which handled
compact Objects, Arrays' and primitives' prototype methods, and sent the rest
to the complete lookup (`fs_read_named_property_slow`, the prototype walk and
`propertymap_get`'s linear scan). With units on sites that took a detour
before the same complete lookup, so these reads got slower than without
cells. The miss path now serves them from the cell too:

- **`length` of strings and Arrays** returns the intrinsic length directly.
- **Dictionary-mode Objects** (more than 64 keys, accessors, non-default
  attributes, `Math`, a namespace object such as TypeScript's) keep their own
  property's entry index in the cell's first word, which is the slot hint of
  compact receivers; the key at that entry validates it, since keys are
  unique within a map (`fs_read_own_entry_at`). A getter there is called.
- **Functions** with a property map (`F.prototype`, static methods) read
  their own properties the same way (`fs_read_function_at`). A name whose
  absence the function map's key filter proves (`f.call`, `f.apply`) is read
  from the function's prototype through the holder hint, marked -5 in the
  receiver word, as Arrays (-2), strings (-3) and Numbers (-4) are.
- **Chains a site cannot record** (`fs_read_inherited_fill`) mark the cell
  (-1 in the depth word) for that receiver shape, so later reads take the
  complete lookup once instead of walking for a record and then again.
- **Stores to an existing writable data property of a dictionary** write it
  through the cell's entry index (`set_property_value_miss`).

Instructions per iteration of `for (...) { BODY }` in a function, unit mode,
the empty loop (`t = i`) is 137-143:

| Body | Trunk | Units with sites | This step |
| --- | ---: | ---: | ---: |
| `t = big.k40` (80-key dictionary) | 587 | 682 | 346 |
| `t = Math.PI` (includes the global read of `Math`) | 720 | 815 | 478 |
| `t = P.prototype` | 771 | 924 | 595 |
| `t = s.length` / `t = a.length` | 458 / 453 | 519 / 514 | 353 / 247 |
| `t = g.v` (getter on a literal) | 866 | 961 | 712 |
| `big.k40 = i` | 1,215 | 1,382 | 423 |

(test262-profile build for this step; the Wasm code is the same as release.)
