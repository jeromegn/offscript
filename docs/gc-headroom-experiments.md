# GC headroom experiments (2026-11-09)

Question: with 5–10% more resident memory allowed, how much collection time
can heap sizing buy? Measured on main bf433201 (small integers on), release
build, native units, one run each on CPU 14. The knobs were measurement-only
environment variables and are not in the tree.

## Where collection time is

| Workload | Run | GC | Share | Full | Minor | GC heap | Promoted | Allocated |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-vdom | 634 ms | 72.7 ms | 11.5% | 53 | 173 | 6.1 MB | 92.6 MB | 339 MB |
| octane-earley-boyer | 382 ms | 35.5 ms | 9.3% | 15 | 65 | 14.5 MB | 63.3 MB | 268 MB |
| app-functional | 962 ms | 69.1 ms | 7.2% | 41 | 323 | 8.5 MB | 47.1 MB | 769 MB |
| app-json | 1,970 ms | 140.7 ms | 7.1% | 27 | 362 | 48.2 MB | 226.3 MB | 1,966 MB |
| tooling-acorn | 737 ms | 51.2 ms | 6.9% | 6 | 45 | 45.9 MB | 79.5 MB | 208 MB |
| app-objects | 596 ms | 30.1 ms | 5.1% | 31 | 195 | 6.9 MB | 80.9 MB | 387 MB |
| app-templating | 748 ms | 30.3 ms | 4.0% | 32 | 266 | 7.9 MB | 56.5 MB | 553 MB |
| app-classes | 627 ms | 23.0 ms | 3.7% | 22 | 244 | 3.4 MB | 16.3 MB | 277 MB |
| app-mapset | 786 ms | 24.7 ms | 3.1% | 13 | 68 | 10.9 MB | 28.9 MB | 196 MB |
| app-text | 539 ms | 13.0 ms | 2.4% | 13 | 118 | 8.7 MB | 50.4 MB | 269 MB |
| zoo-splay | 799 ms | 262.0 ms | 32.8% | 9 | 7 | 268.7 MB | 15.3 MB | 665 MB |

Seven other workloads spend under 3%. Process peak RSS is 24–34 MB for the
small heaps, 70–73 MB for app-json and tooling-acorn, 289 MB for zoo-splay.

The small heaps promote 10–27% of what they allocate: an object that
survives one minor collection moves to the old space, where only a full
collection frees it. app-vdom keeps 1.3 MB alive and promotes 92.6 MB.

## What was tried

GC time in ms (base, then each setting):

| Workload | Base | Nursery 1/2 of heap | Fill to 30% | Fill to 25% under 16 MiB | +512 KiB live | +1 MiB live |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| app-vdom | 70.6 | 80.0 | 57.4 | 48.2 | 57.5 | 48.0 |
| app-objects | 30.8 | 59.5 | 36.6 | 21.7 | 36.4 | 36.6 |
| app-functional | 68.9 | 250.1 | 29.6 | 27.0 | 38.6 | 30.2 |
| app-templating | 30.3 | 75.8 | 23.5 | 22.0 | 23.2 | 21.9 |
| octane-earley-boyer | 35.6 | 36.7 | 36.7 | 47.9 | 40.4 | 47.4 |
| app-json | 139.0 | 147.2 | 115.6 | 140.5 | 145.2 | 151.2 |
| tooling-acorn | 54.2 | 55.7 | 41.0 | 63.8 | 53.4 | 65.2 |
| app-classes | 22.9 | 85.5 | 17.0 | 13.7 | 17.1 | 14.1 |

- **A larger nursery share** leaves too little old space for a minor
  collection to promote into, so nearly every collection becomes a full one.
- **Filling the heap less before growing** (40% today) cuts GC time on the
  small heaps by a quarter to a half, for 2–8 MB more heap each. Applied to
  every heap it adds 12 MB to app-json and 38 MB to tooling-acorn.
- **Restricting that to small heaps** (by capacity, or by live size) still
  grows tooling-acorn from 45.9 MB to 67.3 MB: fewer early collections leave
  promoted garbage counted as live at the next growth, which sizes the heap
  at three times that.
- **Counting 512 KiB more as live** is the only setting that left
  tooling-acorn and app-json alone: GC time −8% summed over ten workloads
  (495 → 453 ms), about 0.5% of run time, for about 2 MB on the small heaps.
  At 1 MiB tooling-acorn grows again.

Resident-memory readings moved by about 5 MB between sweeps of the same
setting, so the RSS cost of each is known only from the GC heap sizes.

## Conclusion

Sizing trades a few megabytes for a few tenths of a percent of run time,
and the settings interact with growth in steps: none is worth landing.

## Would an aging nursery help? (measured, not built)

An aging nursery promotes an object at its second minor collection. It
saves the objects that die between one and two nursery fills, and copies
every other survivor twice.

Promoted MB by nursery size, heap held at 184 MB so that only the nursery
size varies:

| Workload | 1 MiB | 2 MiB | 4 MiB | 8 MiB |
| --- | ---: | ---: | ---: | ---: |
| app-vdom | 58.8 | 56.7 | 42.3 | 28.3 |
| app-objects | 46.4 | 43.7 | 42.2 | 27.8 |
| app-functional | 40.5 | 36.5 | 25.6 | 19.0 |
| app-templating | 39.3 | 40.9 | 37.9 | 34.0 |
| octane-earley-boyer | 37.5 | 30.8 | 25.0 | 19.9 |
| app-classes | 5.7 | 5.1 | 4.7 | 2.9 |
| app-text | 22.2 | 19.9 | 12.7 | 6.4 |

With P(N) the bytes promoted at nursery size N, aging at size N promotes
about 2·P(2N) − P(N). At each workload's real nursery size (a quarter of
its heap) that is 9% to 28% less for app-objects, app-templating,
app-classes and app-vdom, 38% for earley-boyer, and 60% to 73% for
app-functional and app-text: most promoted objects live for several
megabytes of allocation, longer than one more nursery fill.

Collection costs on main: a minor collection takes about 0.3 ns per byte it
copies, a full one about 0.5 ns per live byte.

| Workload | Minor | Full | Aging: full saved | Aging: second copies | Net |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-vdom | 27.1 ms | 44.6 ms | −12 ms | +19 ms | worse |
| app-objects | 15.3 ms | 13.1 ms | −1 ms | +14 ms | worse |
| octane-earley-boyer | 14.7 ms | 20.0 ms | −8 ms | +9 ms | even |
| app-functional | 9.3 ms | 55.9 ms | −34 ms | +4 ms | −30 ms (3% of the run) |

The last three columns are the model's estimates, not measurements. An
aging nursery pays on app-functional and app-text and loses on the others,
so it was not built.

## Pauses

Each pause, native units (`FERROSCRIPT_GC_LOG=2`):

| Workload | Pauses | p50 | p99 | Longest | Over 8 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| page load script (tiered) | 4 | 0.5 ms | 3.2 ms | 3.2 ms | 0 |
| app-vdom | 226 | 0.2 ms | 1.0 ms | 1.1 ms | 0 |
| app-functional | 364 | 0.01 ms | 1.6 ms | 1.9 ms | 0 |
| app-eventloop | 153 | 0.04 ms | 0.6 ms | 0.7 ms | 0 |
| octane-pdfjs | 231 | 0.02 ms | 1.7 ms | 1.8 ms | 0 |
| app-json | 389 | 0.04 ms | 5.1 ms | 5.5 ms | 0 |
| tooling-acorn | 51 | 0.7 ms | 9.9 ms | 9.9 ms | 1 |
| tooling-babel-parser | 51 | 0.4 ms | 12.1 ms | 12.1 ms | 2 |
| octane-typescript | 12 | 3.5 ms | 33.7 ms | 33.7 ms | 4 |
| zoo-splay | 16 | 3.3 ms | 51.8 ms | 51.8 ms | 7 |

Minor collections stay under 3.3 ms everywhere. A full collection pauses
for 0.5 to 0.9 ms per megabyte alive, so only heaps with more than about
10 MB alive pause for longer than 8 ms. `FERROSCRIPT_GC_INCREMENTAL=1`
halves splay's longest pause (51.8 → 24.1 ms, GC time +18%) and does
nothing for octane-typescript: its long pauses are the full collections a
growing heap runs before each growth, which never mark incrementally.

## Shortening growth-phase pauses with the existing switches (not landed)

A growing heap extends its nursery to the new capacity, and the collection
that follows is a full compaction of everything alive: one per growth step,
each longer than the last. Skipping some would lower their number, not the
longest one, which runs at the final size.

The collector can instead stop the nursery when a heap grows and survival
is high, then sweep with incremental marking (`resize_space`, incremental
only, old space of at least 16 MiB). Lowering the survival threshold from
75% to 40% (`FERROSCRIPT_GC_SURVIVAL_LIMIT=40`) with
`FERROSCRIPT_GC_INCREMENTAL=1` makes it apply to more heaps. Best of three
runs:

| Workload | Run | GC time | Longest pause | Peak RSS |
| --- | ---: | ---: | ---: | ---: |
| octane-typescript | 863 → 850 ms | 115 → 107 ms | 36.1 → 17.2 ms | 156 → 126 MiB |
| tooling-babel-parser | 708 → 794 ms | 44 → 106 ms | 10.1 → 19.4 ms | 74 → 110 MiB |
| tooling-acorn | 736 → 783 ms | 51 → 72 ms | 9.0 → 24.3 ms | 73 → 114 MiB |
| app-json | 1,959 → 1,976 ms | 136 → 143 ms | 5.4 → 5.5 ms | 70 → 71 MiB |
| zoo-splay | 792 → 835 ms | 259 → 306 ms | 51.9 → 24.0 ms | 289 → 285 MiB |

It halves the longest pause where most of the heap survives and doubles it
for the parsers, whose garbage a nursery collects cheaply. Even where it
helps, the final pause of an incremental cycle is 17 to 24 ms at 40 MB
alive. Short pauses on large heaps need marking that runs alongside a
working nursery and a barrier that lets new objects go untraced
(docs/gc-major.md recommends the same); no switch setting gets there.
