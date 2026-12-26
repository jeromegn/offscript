# Shared layout guards

`OFFSCRIPT_SHAPE_OPT=1` changes how promoted functions read several
properties of one object. It is off by default while measured.

Ordinarily each read compares the object's shape with a cache cell of its own.
With the switch, the first read in a region checks the object against a small
layout record. The other reads load a slot number from that record and then
the value. A region can cross branches, `typeof` tests, strict comparisons and
inner loops. It ends at anything that could run JavaScript, change a layout or
replace the receiver. When the next instruction converts a field to
a condition, the compiler tests immediate boolean and null values directly.
Other values use the usual conversion on the value already read.

A region adopts the first layout that two consecutive entries see, and keeps
it. This prevents another activation from changing slot numbers while a guard
holds. An object with another layout uses the ordinary reads. So do
accessors, absent and inherited names, frozen or reconfigured objects,
dictionaries, proxies and arrays. Method lookups and stores are not grouped.

A region needs three reads, or two that would both call the shared runtime. A
function gets at most eight regions and 32 grouped reads, and a batch 256
reads. A record takes 8 bytes plus 4 per distinct name in each worker's linear
memory. No object or closure is retained.

## Costs

- Each grouped read keeps its ordinary call on the miss path, so generated
  code grows.
- A region that alternates between layouts pays for a guard that fails. It
  cannot adopt a second layout.
- A name that is absent or an accessor on the adopted layout proves the
  receiver again after each read.

## Inspecting a run

`OFFSCRIPT_TIER_STATS=1` prints an `offscript-shape-layouts` line per batch
with the regions, reads and fields it grouped. `OFFSCRIPT_GUARD_STATS=1`, in
builds with adaptive code generation, counts `layout_guard`, `layout_read` and
`layout_miss`. The first entries of each region always miss while it learns.
Disable both when timing. The switch is part of the compilation cache key.
