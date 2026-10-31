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
