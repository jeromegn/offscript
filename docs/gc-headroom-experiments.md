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
and the settings interact with growth in steps: none is worth landing. The
time is in promoted garbage. A nursery that keeps a survivor for a second
minor collection before promoting it would remove most full collections on
the small heaps (app-vdom's 53 cost about 40 ms of its 73 ms), at the cost
of a survivor space of about a quarter of the nursery.
