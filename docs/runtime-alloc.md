# Runtime allocation and strings lane

Session baseline c262e4b4. Retained changes:

| Commit | Change | Isolated evidence |
| --- | --- | --- |
| 3e5122a3 | Share empty substring / JSON results | 100k JSON parses: -1.257% instructions |
| 911195d5, 93adc1e4 | Allocation probe supports both String layouts | Focused test passes with and without string optimization |
| 5f9f8753 | Remove redundant Array.join allocations | Empty: -19.844%; 12 nonempty controls: -1.447 to -3.325% |

## Cost and ownership

Empty substring/JSON results reuse the existing flat empty primitive. Bootstrap
construction and other placeholders retain their old paths. The pool was already
rooted, has no rope or append ownership, cannot grow or retain application data,
and keeps boxed String objects independent.

Array.join converts its separator before the empty return. It uses the existing
bounded character pool for the default comma and carries a nullable conversion
local until refining it after the branch. This avoids a discarded placeholder;
a non-null local assigned only inside branches fails Wasm lexical validation.
Empty joins return before allocating the result's backing array. Receiver length
conversion, separator hooks/errors, element order and the general path remain.

## Equivalent-work measurements

Ready runtimes, warm units, CPUs 20–29, shared host. Baseline has three counts;
final matrix one plus instruction profiles; focused probes have three counts.
All 20 fixed-work drivers pass. Total process instructions:
226.170222 -> 226.174729G (+0.0020%, flat).

| Workload | Own before G | Own final G | Change |
| --- | ---: | ---: | ---: |
| splay | 4.943296 | 4.942100 | -0.024% |
| pdfjs | 3.489166 | 3.489147 | -0.001% |
| earley-boyer | 1.061486 | 1.061495 | +0.001% |
| typescript | 17.215270 | 17.215223 | -0.000% |
| page | 0.454928 | 0.455663 | +0.162% |
| startup | 0.026877 | 0.026880 | +0.011% |

Nonempty join controls cover byte/wide strings of 1/8/128 units with default
and explicit separators. Every case improves, from -1.447 to -3.325%. Empty
100k joins: 0.192078 -> 0.153961G (-19.844%); empty JSON parses:
0.238571 -> 0.235572G (-1.257%).

Final runtime native text / cwasm remain 8,593,408 / 12,273,616 B.
Raw Wasm: 1,574,956 -> 1,574,976 B (+20 B). Runtime Wasm/native text match release exactly, as do all 20 unit Wasm
files and 38 common unit native text sections. Release/main totals are
223.383687/246.029083G (-9.204%); this includes inherited work.
All six Zoo instruction kernels are below supplied main. New wall/timed Zoo
scores were unavailable because both quiet cores were leased.

## Allocation and live heap

Whole-module allocation-operator census excludes global initializers. String
wrappers are 32 B including the compiler's optional cached-length field.

| Probe | Allocations before / after | Live objects before / after | Live B before / after |
| --- | ---: | ---: | ---: |
| 1k held empty JSON parses | 15,475 / 14,475 | 6,641 / 5,641 | 273,448 / 241,448 |
| 1k held empty joins | 13,474 / 9,474 | 7,642 / 6,642 | 289,480 / 273,480 |

Per default empty join, a placeholder wrapper, comma wrapper/backing and result
backing disappear. Only the result backing was retained with the returned value;
the other three were temporary. The returned empty wrapper remains independent.
The census's named-property-free Array literal uses boxed storage. Numeric empty
arrays also skip their general-path temporary list; that extra saving is expected.
Splay remains 5,129,891 allocations / 338,352 live B; Binarytrees10 remains
347,350 / 236,984 B. Page: 114,985 -> 114,969 allocations; live bytes
2,894,784 -> 2,894,792. No general resident-memory improvement is claimed.

## Correctness and audit

474 library tests pass / 22 ignored. Eight final whole-module string variants
pass in shipping and unoptimized modes. Final threshold-2 encode-checked and
threshold-inf independently linked selections pass, eight variants each.
The expanded regression covers empty aliases, boxed identity, getter/ToString
order, separator exceptions and absence of element reads on an empty receiver.

No object layout, unit format, host crossing, cache growth or copied-byte count
changes. The existing character/empty pools bound retention exactly as before.
Nonempty joins still copy their output once. The new conversion local holds only
an already-needed separator until the call returns. No test262, merge, stash or
push. agents.py check and diff checks pass.

## Release memory and preparation

Source-cold page, ready runtime/engines, five release/main runs: least RSS
65.7/67.5 MiB; median faults 11,333/11,182. This is not an isolated allocation
or private-memory win. Small RSS deltas on this host are noisy.
Ready Bowser preparation, three release/main runs: base 0.932387/0.933609G
instructions, 9,938/9,909 faults, least RSS 59,456/60,380 KiB; TypeScript
1.349729/1.351583G, 16,989/16,983 faults, 81,404/82,372 KiB.
Startup: 0.060972/0.061046G, 1,570/1,533 faults, 29,084/30,192 KiB.
Main CLI SHA prefix: 3b5e5455b04111f5.

Ready-runtime direct QuickJS comparison (three counts, CPU 29): base
0.9326/1.6178G, 57.5/35.0 MiB, 10,052/8,634 faults; TypeScript
1.3504/2.2927G, 79.0/66.2 MiB, 17,262/16,666 faults; page
1.1519/1.6573G, 65.8/35.0 MiB, 11,408/8,679 faults.

## Retarget

Integrator's updated standing brief targets incremental private memory, with
measurement before code changes. Baseline and component attribution are in
[mem-private.md](mem-private.md). The updated top section retains automatic
landing, so no manual merge or landing marker is needed.

## Discarded trials and remaining costs

Universal create_empty_string pooling removed only 320 of 5,129,891 Splay
allocations, including nine bootstrap wrappers / 288 live B. Splay improved
3.42%, but Earley-Boyer cost 2.66%, PDF.js 0.42% and tiered page 6.3–7.1%.
A corrected same-host native-image overlay reproduced these effects. Early
overlays with relocated executable cache keys / incorrect permissions were
invalidated by perf-map symbol-size checks. No universal pooling ships.

Unrolling tiny copies grew fs_string_write's frame from 0x60 to 0x70 B and
raised most 1/2/3/5/8/32/128-unit byte/wide probes by 0.7–1.4%; discarded.
Ordinary objects still allocate a separate values backing. Other placeholder
callers remain outside this change; broad replacement is not justified by the
GC results above. The prep/RSS gap to QuickJS remains an architectural target.

Receipts: target/runtime-loop-work/alloc-s9-{before,join-packed,release,
empty-micro-packed,join-controls-packed}; s9-{json-census,packed-join-census,
packed-census,matched-v2,final-prepare,page-rss,vsq}. Historic matrices and earlier
landed allocation work: runtime-perf.md.
