# Runtime allocation and shapes lane

## Delivered this session

| Commit | Change |
| --- | --- |
| e4738c60 | Separate literal count from backing capacity; reuse alignment padding. |
| 62a6f726 | Compute a verified literal cache hint once per static site. |
| 22ff786f | Keep five-field backings on their previous later-growth sequence. |

Final policy pads only one- and three-field fast literals. Four-byte references
already pay for an even slot count under eight-byte GC alignment. A subsequent
own-property append reuses that slot. Logical size is explicit, so reflection,
ordering, descriptors and dictionary fallback ignore spare capacity. Values stay
fresh per object; no new wrapper, map, cache or GC root is introduced.

Five fields stay exact: padding five to six would later double to twelve instead
of ten after two appends, retaining eight more bytes. The guard removes that
tradeoff. Generic large-literal padding from the previous batch is unchanged.
An unused padded slot adds a null store/GC trace until filled; later growth of
widths 1/3 rejoins the old sequence (1 -> 2 -> 4, 3 -> 4 -> 6).

Static UTF-16 names are hashed at compile time. The slot and count share one
immediate argument. The existing store-local 256-entry cache still verifies all
relocated keys, count and default attributes; collisions take normal shape
transitions and the general fallback. The lazy-unit identity is v13 for the
packed ABI. No runtime conversion, copy or retained metadata is added.

## Isolated measurements

Merged starting point 928f8b00; initial/final snapshots alloc-count-baseline /
alloc-guard-full. Two exact process instruction counts per case, same runtime-loop
host profile, runtime and units primed untimed, CPUs 20–29, no timing lock.

| Workload | Initial G | Final G | Change |
| --- | ---: | ---: | ---: |
| splay | 3.956543 | 3.947623 | -0.225% |
| plb-binarytrees | 0.173009 | 0.171728 | -0.740% |
| page | 0.441211 | 0.443413 | +0.499% |
| startup | 0.026716 | 0.026752 | +0.138% |
| Aggregate, 20 cases | 253.948918 | 253.960719 | +0.0046% |

The aggregate is flat; page warm counts vary with tiered scheduling. All Zoo
fixed-work cases complete. Full matrix and the current top 50 are in runtime-perf.md.

100,000 constructions: final one-/three-field literals plus one append improve
about 8.9%/10.9% instructions. Five-field plus one append retains baseline
allocation behavior and improves about 0.4% from hashing. The final guard alone
improves five fields + two appends 0.81% and no-append 0.59%; it gives up the
prototype's one-append win. No-append widths 1–6 remain flat or better overall.

200,000 held three-field objects plus append, three counts per binary, CPU 28:
642.254 -> 609.225M instructions (-5.14%); faults 8,581 -> 7,624 (-11.15%).
Median RSS 46,340 -> 43,516 KiB (45.3 -> 42.5 MiB). This 2.8 MiB delta is
within the user's stated RSS noise range; do not present it as a robust RSS win.
The initial padding-only run showed a larger 4.7 MiB median difference.

10,000 held objects, whole-module GC census: 56,328 -> 46,328 allocation
operations (-17.75%). After full GC: 1,396,208 -> 1,316,208 live bytes (-80,000);
both retain 35,503 live objects. Each object's retained backing shrinks 40 -> 32
bytes, while a backing allocation/copy disappears. Linked CLI collector counters
fall two minor collections -> one; resident GC heap 2,404,352 -> 1,806,336 bytes.
These allocation/live-byte results are separate from peak resident memory.

Whole-module fixed-work census: binarytrees10 stays 347,191 allocations and
238,920 live bytes; Splay 5,129,726 -> 5,129,689 allocations, unchanged 340,160
live bytes. The Splay unit is byte-identical across the final growth guard.

## Release, preparation and QuickJS

Own release CLI/probe built with agent-cargo. Runtime Wasm/native text and all
20 common unit Wasm files agree across iteration/release profiles. All 38 common native
unit text sections also match. The helper loses all five
multiply-by-31 instructions, shrinking 3,711 -> 3,510 native bytes. Runtime raw
Wasm grows 1,013 bytes; native text/cwasm grow 8,192 bytes (text +0.095%).

Frozen main CLI SHA256 7093ff1356d68339; prepare probe c22e9c6cad6c4f70. Release
vs main includes changes integrated before this session: Splay -1.726%,
binarytrees10 -1.136%, warm page -1.575%, startup -0.026% instructions.
Bowser preparation vs main: base +0.0033%, TypeScript +0.0259%, startup -0.15%.
These are effectively flat preparation results, not isolated lane improvements.

Seven-run head-to-head, CPU 14 lease, shared host, runtimes primed untimed;
wall medians, least RSS, median process faults:

| Workload | Wall s F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| prepare base.js | 0.119 / 0.153 | 60.7 / 34.9 | 9906 / 8630 |
| prepare typescript.js | 0.211 / 0.241 | 81.8 / 66.2 | 17136 / 16665 |
| page (prepare + run) | 0.154 / 0.164 | 68.8 / 35.1 | 11236 / 8681 |

Ferroscript still loses page/preparation RSS and faults. The broad overnight
QuickJS goal is not achieved. Page private-memory samples depend on shared code
mappings; they do not establish a causal memory win. Exact direct instruction
head-to-head and sampled private data are in runtime-perf.md.

All 17 Zoo suites (19 scores with latency) completed three alternating wall runs
before the final growth guard. Geomean and individual scores are in runtime-perf.md;
large wall swings remain despite the CPU lease. Final instruction matrix is the
primary speed evidence. No wall-score gate exception is requested.

## Correctness and reproduction

469 library tests pass (before the final allocation-only guard), 22 ignored.
After the guard, six focused whole-module variants pass; encode-checked threshold-2
CLI capacity/collision cases pass. Filtered corpus: threshold 2, four cases,
14 native compilations, zero failures; independent inf, six cases, zero failures.
A shared-cache baseline -> new-ABI CLI replay passes. No Test262 was run.
agents.py check and git diff --check pass. No merge/rebase, stash, push, protected
file edits, or landing signal this session.

All scratch and measurement artifacts are under target/runtime-loop-work/:
alloc-guard-{full,release,prepare,vsq,private,head-instructions}, alloc-growth-memory,
small-literal-memory, alloc-final-census, alloc-final-zoo-scores. Loops precompile
and prime each binary/configuration untimed. Compilation is excluded from runtime
numbers. Helper instruction estimates are samples; call counts remain unavailable.

## Remaining costs

fs_string_write is still the largest family helper: linear-memory UTF-16 to GC
stores retain per-unit bounds/address checks. Prior short-copy unrolling lost
1–3%; no Wasmtime edits here. The six-field shaped-literal limit remains.
Binarytrees10 creates 135,854 two-reference backings: 3,260,496 allocated bytes
in array headers/payload. Inlining two references would remove each 24-byte array
but add eight bytes to Object, an expected net 16-byte saving per node. That
needs a joint property-access/layout design and measurement, not extra flags on
hot reads. It is a traffic estimate, not a measured resident-memory reduction.
Previous bulk-copy, shape-transition and string-padding wins remain delivered;
full historical evidence is in runtime-perf.md. Generic odd-capacity later-growth
tradeoffs should be measured before extending this padding policy further.
