# Merged data segments

Lane: data-segments.

## Problem

Every string literal, name and table of a compiled program was its own active
data segment: `print(1)` at `0c9b32e` carried 1,638 segments. Each costs a
segment header in the binary (flags, an `i32.const` offset expression, `end`
and a length, about 6 bytes), a line of WAT text to print and parse, and an
entry for Wasmtime to validate and apply at instantiation.

## Change

`WatModule`'s printer (`vendor/tarnik-ast/src/lib.rs`, `merged_data_segments`)
emits the active segments sorted by offset, joining neighbours whose gap is at
most 8 bytes (alignment padding and the 4 bytes reserved for each empty
string) and writing those gaps as zeros. Memory starts zeroed and every byte
keeps its address, so the initial memory is identical, and everything that
depends on an offset is unaffected: literal `StaticString` offsets, the name
table and name index, the slot caches (reserved space, never a segment), the
data a separately compiled unit seeds from its runtime's manifest and its own
passive segment (emitted by `units.rs`, not by the printer), the realms'
per-realm data and the toString source descriptors (ordinary `add_data`
segments). `module.data` itself is unchanged, so passes that read the
segments still see one entry per string.

Zero-filling a gap is only correct when no segment covers it, so if any two
segments overlap the printer keeps them exactly as before. Empty segments are
dropped: an empty active segment writes nothing. The RegExp and normalizer
linkers count the module's data segments when they append the engines' own
(for their separate memories) and shift indices by that count, so they follow
the smaller count unchanged; nothing refers to a data segment by index
otherwise (`memory.init` and `data.drop` only name the units' passive
segment).

## Measurements

`print(1)`: 1,638 segments become 1, the data section shrinks from 157,459 to
148,025 bytes (1,630 bytes of gap zeros added, about 11,000 bytes of headers
removed) and the module from 873,384 to 863,955 bytes (-1.1%).

| Output bytes | Before | After |
| --- | ---: | ---: |
| `print(1)` | 873,384 | 863,955 |
| raytrace | 1,301,689 | 1,290,837 |
| richards | 1,273,207 | 1,262,886 |
| navier-stokes | 1,281,251 | 1,270,766 |
| deltablue | 1,291,654 | 1,281,035 |
| splay | 906,616 | 896,477 |
| crypto | 1,372,058 | 1,360,169 |

Compiling `print(1)` (`ferroscript compile`, user-space instructions, three
runs): 7,995.8 M -> 7,967.2 M (-0.36%), from printing and parsing fewer WAT
lines. Running it (`ferroscript run` of the compiled module, almost all
Wasmtime compilation): 33,715.8 M -> 33,710.6 M (-0.02%): Wasmtime's
compilation does not depend on the segment count.
