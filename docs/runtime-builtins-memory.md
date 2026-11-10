# Peak memory after the runtime built-ins round (7884bcd2..52be5e3a)

Measured 2026-11-10 on agent/rt-memory (branch head d3702b1a). The question
was why peak RSS rose by 3 to 6 MiB per process after the eight runtime
commits described in docs/runtime-builtins-app.md. The short answer: none of
the eight commits retains more memory. The rise combines two effects.

1. **File-backed pages (about 3 to 5 MiB): page-cache state, not code.** The
   amount of the runtime `.cwasm` and of the `ferroscript` binary that a page
   fault maps depends on the size of the page-cache folios that hold those
   files. A runtime cache just written by the compiling run is held in large
   folios, and the kernel maps a large folio whole on a fault. A file read
   back after eviction is held in small folios. With the page cache in the
   same state, every build from c2dbd270 to d3702b1a maps the same amount,
   within 0.4 MiB.
2. **Anonymous pages on app-functional (+3.1 MiB): GC heap sizing.** One
   full collection that runs during a transient peak of live data pushes the
   heap past the 40% growth threshold. Commits 1f115ea5 and 8abb66cf shift
   collection timing so that this happens; d539741e and 87127e3f shift it
   back. The heap grows from 8.13 to 10.94 MiB, which saves about 0.5% of the
   instructions on this workload.

No runtime change is proposed. A possible collector-policy change is
described at the end.

## Method

- Each commit was built in this worktree
  (`scripts/agent-cargo.sh rustc --release --bin ferroscript`) and copied to
  `target/mem/ferroscript-COMMIT`. Each binary has its own cache directory
  (`FERROSCRIPT_CACHE_DIR`, mode 700), filled by one untimed run.
- A peak is the maximum `RssAnon` and `RssFile` read from
  `/proc/PID/status` every 5 ms. The smaps sample is the one taken at the
  `RssFile` peak. The table also gives `time -f %M` and the
  `FERROSCRIPT_TIMINGS=1` lines. GC statistics are deterministic for each
  binary.
- **Page-cache control.** Before the measured runs of each binary, its
  executable and its cache files are evicted
  (`posix_fadvise(POSIX_FADV_DONTNEED)`), and one priming run then reads
  them back through mmap faults. The measured runs that follow all see the
  same small-folio page cache. Without this step, `RssFile` depends on how
  the files entered the page cache (see below).
- c2dbd270 is not the parent of the eight commits: it is 7884bcd2 plus
  f9a106a6, a tiered-only change. 7884bcd2 is therefore measured as well. The
  two binaries give identical non-tiered results.

## Results (MiB; two runs; controlled page cache)

| Workload | Build | RssAnon | RssFile | GC capacity | Collections (full) |
| --- | --- | ---: | ---: | ---: | ---: |
| zoo-richards | c2dbd270 | 4.60 | 13.38–13.61 | 4.00 | 1 (0) |
| | 7884bcd2 | 4.60–4.61 | 13.45–13.48 | 4.00 | 1 (0) |
| | 1f115ea5 | 4.61 | 13.52 | 4.00 | 1 (0) |
| | 87127e3f | 4.61–4.63 | 13.46–13.50 | 4.00 | 1 (0) |
| | 8abb66cf | 4.61 | 13.80–13.91 | 4.00 | 1 (0) |
| | 52be5e3a | 4.62 | 13.73–13.81 | 4.00 | 1 (0) |
| | d3702b1a | 4.61 | 13.78–13.84 | 4.00 | 1 (0) |
| app-functional | c2dbd270 | 11.96 | 15.93–15.98 | 8.13 | 364 (41) |
| | 7884bcd2 | 11.95 | 16.11–16.35 | 8.13 | 364 (41) |
| | 1f115ea5 | 14.98–14.99 | 15.70–16.04 | **10.94** | 330 (37) |
| | 87127e3f | 11.97 | 15.95–15.98 | 8.13 | 343 (41) |
| | 8abb66cf | 14.99–15.00 | 15.75–16.12 | **10.94** | 260 (17) |
| | d3702b1a | 14.73 | 15.75–15.86 | 10.69 | 254 (15) |
| app-vdom | c2dbd270 | 9.60–9.61 | 15.99–16.01 | 5.81 | 226 (53) |
| | 7884bcd2 | 9.60 | 16.18–16.45 | 5.81 | 226 (53) |
| | d3702b1a | 9.66–9.67 | 15.78–15.79 | 5.88 | 177 (45) |
| app-objects | c2dbd270 | 10.45–10.46 | 15.48–15.53 | 6.56 | 226 (31) |
| | 7884bcd2 | 10.44–10.46 | 15.72–16.06 | 6.56 | 226 (31) |
| | d3702b1a | 10.46 | 15.55–15.57 | 6.56 | 172 (30) |
| app-classes | c2dbd270 | 6.63 | 15.44–15.59 | 4.00 | 266 (22) |
| | 7884bcd2 | 6.63–6.64 | 15.50–15.77 | 4.00 | 266 (22) |
| | d3702b1a | 6.60–6.61 | 15.21 | 4.00 | 254 (23) |

Linear memory and GC resident bytes match between builds. On richards the
GC heap has 1.38 MB resident in every build, and linear memory is 524,288
bytes. For the tiered page (`run --tiered page.js`), the 5 ms sampler misses
the peak. `time -f %M` gives 70.3–70.9 MiB at c2dbd270, 70.6–70.8 at
7884bcd2 and 70.3–71.3 at d3702b1a. The page's `RssFile` (28.5–36.1 MiB in
any build) depends on whether a tiered compilation is resident in the
sampled window: the binary's mapping varies between 17 and 25 MiB.

The GC capacity of the other workloads, bisected over all eight commits, is
flat. app-vdom stays between 5.75 and 6.13 MiB,
app-objects at 6.56 and app-classes at 4.00. Both of the page's builds keep
the 4 MiB initial heap.

## File-backed pages

Breakdown at the `RssFile` peak on zoo-richards (KiB, controlled page
cache):

| Mapping | c2dbd270 | 52be5e3a | Kind |
| --- | ---: | ---: | --- |
| `ferroscript` binary | 7,552 (6,344 clean + 1,200 dirty) | 7,880 (6,676 + 1,196) | clean page cache, plus relocated data (dirty pages, counted in RssAnon) |
| runtime `.cwasm` | 4,736 (4,680 clean + 56 dirty) | 4,776 (4,720 + 56) | clean page cache, plus a few copy-on-write pages |
| unit `.cwasm` | 408 | 408 | clean page cache |
| libc, libm, ld.so, libgcc | 2,292 | 2,320 | shared |

The runtime `.cwasm` grew by 45 KB (12,205,400 to 12,250,624 bytes). Its
mapped part changes with the code layout of each build (4,592–4,972 KiB
across the builds) and does not follow the commits.

**Folio size decides the mapping.** For a test, the runtime `.cwasm` of
c2dbd270 was rewritten under the same name with the same bytes, using
writes of different sizes. zoo-richards was then run, with the binary
unchanged:

| How the `.cwasm` entered the page cache | `.cwasm` Rss | Process RssFile |
| --- | ---: | ---: |
| written by the compiling run (one large write) | 9,636–9,892 KiB | 18.9–19.3 MiB |
| rewritten with 16 MiB writes | 9,892 | 19.3 |
| rewritten with 2 MiB writes | 9,380 | 18.7–18.9 |
| rewritten with 64 KiB writes | 5,288 | 14.7–14.8 |
| rewritten with 4 KiB writes | 5,288–5,480 | 14.7–14.9 |
| evicted, then read back by the run's own faults | 4,736–4,812 | 13.4–14.3 |
| evicted, then read with `cat` | 5,200–5,288 | 15.0–15.3 |

The pages a run touches are the same in every row (the instruction counts
are identical: 7,834.28 M). Large writes create large folios, and this
kernel (7.3) maps a large folio whole on a fault, whatever the fault-around
window. Mapping more per fault means fewer faults: zoo-richards
takes 1,407 page faults with large folios and 1,452 with small ones. This
matches the 1,447 and 1,494 measured earlier. Wall time is the same within
noise.

Whether large folios are available depends on memory fragmentation when the
file is written. On this host, with no free 2 MiB blocks at the time,
rewriting with 16 MiB writes gave either state from one binary to the next.
This explains the 2 MiB difference between two builds of the same commit,
and why `RssFile` after a fresh compile is not reproducible. The "before"
binary's cache had been read back after eviction, and the "after" binary's
cache had just been written. Measured this way, the same commit shows
anywhere from 13.4 to 19.7 MiB `RssFile` on zoo-richards.

**Private or shared.** These pages are clean page cache. smaps reports them
as `Private_Clean` only because a single process maps them. With two
app-functional processes running at once, each one shows 6,228 KiB of the
runtime `.cwasm` as `Shared_Clean` and 3.2 MiB of PSS. A browser running
many pages therefore holds one copy, and the kernel can reclaim it without
writeback. Two parts are private: the binary's 1.17 MiB of relocated data and
the `.cwasm` file's 56 KiB of copy-on-write pages. Both are in `RssAnon`,
and neither changed between the builds. Pages written by a compiling run show
as `Private_Dirty` (not `Anonymous`) until writeback. docs/mem-private.md
describes the same effect for unit images.

Writing the cache in 64 KiB pieces would lower the reported `RssFile` by
about 4.5 MiB on zoo-richards, at a cost of about 45 extra faults. It would
not change physical memory while the file is cached: the whole file is in
the page cache either way. It is therefore not proposed.

## Anonymous pages on app-functional

The extra 3.1 MiB of `RssAnon` is the GC heap: capacity goes from 8.13 to
10.94 MiB, and the heap is fully resident. Host allocations and linear
memory (589,824 bytes) are unchanged. The collector traces
(`FERROSCRIPT_TIMINGS=1 FERROSCRIPT_GC_TRACE=1`) show the following:

- Every build grows once at start-up, after a full collection finds 2.81 MB
  live, to 8.13 MiB.
- At 7884bcd2, the next 40 full collections find 3.18–3.28 MB live. That is
  37–38.5% of the heap, below the 40% threshold at which it grows instead of
  collecting (`MARK_COMPACT_TARGET_UTILIZATION_PERCENT`, which also applies
  to the generational collector).
- At 1f115ea5, the 37th full collection (event 296 of 334) runs during the
  workload's transient peak and finds 3.77 MB live, which is 44% of the heap.
  The next allocation that fails grows the heap to 3.77 MB / 33% = 10.94 MiB.
  The following full collection finds 3.23 MB live again.
- The growth turns on and off along the series: 1f115ea5 grows, d539741e and
  87127e3f do not, and 8abb66cf grows again. The commits change how much is
  allocated between collections, so a full collection lands at a different
  point in each `run()` iteration. None of them changes what stays live:
  promoted bytes fall from 47.1 MB to 39.0 MB.

What the extra heap buys (N minus 0 instructions, `taskset -c 14`):
1f115ea5 (10.94 MiB, 330 collections) runs 16,877 M instructions and
d539741e (8.13 MiB, 343) runs 16,961 M. d539741e only builds a RegExp's
lastIndex entry directly, so most of the 0.5% difference comes from the
heap size.

app-vdom is not affected: its anonymous memory rises by 0.06 MiB, which is
GC capacity (5.81 to 5.88 MiB).

## All eight app workloads, before round 1 against after round 2

An independent check with other binaries (75e46de1 and d3702b1a, release,
each evicted and primed once; peak `RssAnon` in MiB, three runs each,
identical to 0.1):

| Workload | 75e46de1 | d3702b1a | GC capacity (MiB) | Full collections |
| --- | ---: | ---: | --- | --- |
| app-functional | 12.0 | 14.7 | 8.12 → 10.69 | 41 → 15 |
| app-text | 13.9 | 9.0 | 8.25 → 4.00 | 13 → 24 |
| app-mapset | 14.2 | 14.0 | 10.38 → 10.12 | 13 → 15 |
| app-json | 51.4 | 51.3 | 46.00 → 46.00 | 27 → 26 |
| app-templating | 11.3 | 11.2 | 7.56 → 7.50 | 32 → 31 |
| app-objects | 10.5 | 10.5 | 6.56 → 6.56 | 31 → 30 |
| app-vdom | 9.6 | 9.7 | 5.81 → 5.88 | 53 → 45 |
| app-classes | 6.6 | 6.6 | 4.00 → 4.00 | 22 → 23 |
| zoo-richards | 4.6 | 4.6 | 4.00 → 4.00 | 0 → 0 |

The growth step goes both ways: app-functional's heap takes one more step
and app-text's takes one fewer (4.9 MiB less private memory, with 11 more
full collections). Summed over the eight app workloads, private memory goes
from 129.5 to 127.2 MiB. `RssFile` is equal or up to 0.6 MiB lower after the
two rounds in every row.

## Recommendation

Fix the measurement, not the runtime. Compare builds with the page cache in
the same state (evict, then prime once), or compare `RssAnon` and PSS. Do not
compare `RssFile` across builds whose caches were filled at different times.

For the collector, the decision to grow depends on one sample: the live set
of the last full collection. A full collection during a transient peak
grows the heap permanently. One option is to grow on the smaller of the last
two full collections' live sets, or to refresh the sample before growing, as
the copying path already does with `growth-recheck`. Either would remove
this kind of step, but it would also shift collection counts on growing
workloads. That work belongs to the GC lane, should be measured on the Zoo
gate, and was not tried here.

## Not verified

- The kernel behaviour (large folios mapped whole on a fault) is inferred
  from the write-size experiment and the kernel version (7.3.0). Folio sizes
  were not read directly, because `/proc/kpageflags` needs root.
- The page workload's peak is given only by `time -f %M`, because the 5 ms
  sampler misses it.
- Large-folio-state numbers were taken for one binary only (c2dbd270), since
  that state cannot be reproduced across binaries on this host.
