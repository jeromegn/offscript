# Runtime allocation and shapes lane

## Current session

The fast one-to-six-field literal creator now receives its logical count
separately from backing capacity. One- and three-field reference arrays expose the slot already
paid for by eight-byte GC alignment. A subsequent own-property append can reuse
it. There is no new cache, root, descriptor, representation or retained capacity
in physical bytes; shape verification and dictionary fallbacks are unchanged.
The lazy unit identity changes with the helper ABI.

Two-count fixed-work matrix, same runtime-loop host profile, runtime and units
primed untimed, CPUs 20–29. Isolated baseline is merged HEAD 928f8b00.
Candidate snapshot `alloc-next-before` contains the count/padding change despite
its initial label; its binary contains the v12 literal-count identity. Unchanged
baseline is `alloc-count-baseline`. All artifacts are under target/runtime-loop-work/.

| Workload | Baseline G | Padded G | Change |
| --- | ---: | ---: | ---: |
| Splay | 3.956543 | 3.960588 | +0.102% |
| PdfJS | 3.836520 | 3.837619 | +0.029% |
| binarytrees10 | 0.173009 | 0.173762 | +0.435% |
| page warm | 0.441211 | 0.440083 | -0.256% |
| startup | 0.026716 | 0.026729 | +0.050% |
| aggregate, 20 cases | 253.948918 | 253.965795 | +0.0066% |

One-shot literals pay an extra count argument and null-slot initialization.
100,000 constructions: odd widths cost 0.68–0.79% more without append, and
improve 7.93%/10.13%/10.95% with append at widths 1/3/5. Even widths cost
0.12–0.31%. This is an allocation-pattern win, not a broad matrix speed win.

200,000 held objects, three counts each, runtime/unit warm, CPU 28:

| Fields + append | Baseline / padded G | Median RSS KiB | Median process faults |
| --- | ---: | ---: | ---: |
| 3 + 1 | 0.642260 / 0.612024 | 48,348 / 43,552 | 8,573 / 7,592 |
| 5 + 1 | 0.657465 / 0.630562 | 52,572 / 46,120 | 9,677 / 8,137 |

The held-object RSS differences exceed the user's 3 MiB small-process noise
threshold. They do not establish a page memory improvement. Allocation census
and final batch checks will be recorded after the queued runs finish.
Runtime Wasm grows 797 bytes; native text grows 8,192 bytes (0.095%).
Four whole-module regression variants pass; ordinary and encode-checked tiered
CLI capacity cases pass. No Test262 runs. agents.py check passes.

## Static literal cache hints

Literal values are freshly owned by each object. A compact shape is immutable
shared metadata, and the bounded 256-entry literal cache verifies its exact
key sequence, count and default attributes before reusing it. The compiler now hashes static UTF-16 names once per literal site and packs the
256-entry cache hint beside its logical count. Runtime cache hits still verify
all relocated keys, count and default attributes; collisions use shape transitions
and the existing dictionary fallback. No cache, root or runtime allocation is
added. The lazy unit identity changes to v13 for the packed argument.

Against the padding commit: Splay 3.960588 -> 3.947176G (-0.339%), binarytrees10
0.173762 -> 0.171726G (-1.172%). Net against merged session start: -0.237% /
-0.742%. Other fixed cases remain essentially flat; CodeLoad/page are noisy
(+0.20%/+0.35% net); 20-case total is +0.0027%. Startup is +0.146% in this host
profile; release results will distinguish guest changes from host/cache effects.
100,000-object microprobes improve 0.65–1.19% without append and 0.51–1.03%
with append. Combined with padding, ordinary widths 1–6 are flat or better.
The cache-collision and UTF-16 regression passes the encode-checked tiered CLI.

Cranelift disassembly removes all five multiply-by-31 instructions and shrinks
fs_new_literal from 3,711 to 3,510 bytes (-201). Total native runtime text stays
8,593,408 bytes across the hash change; cwasm shrinks 4,096 bytes. Raw Wasm
adds 216 bytes, mostly larger packed constants in runtime literal callers.
Current fs_string_write remains larger at 1.095G sampled matrix instructions.

## Follow-up growth guard

Restrict the new padding to widths 1 and 3. Their later growth rejoins the old
sequence (1 -> 2 -> 4 and 3 -> 4 -> 6); five padded to six would double to twelve
instead of ten after a second append, retaining eight additional bytes. The
five-field row above describes the prototype, not the final allocation policy.
Against the hash commit, guarded five-field probes improve 0.59% without append,
cost 12.50% with one append (restoring the baseline allocation), and improve
0.81% with two appends. One-/three-field probes remain within 0.01%. Targeted
Splay and binarytrees instruction counts are unchanged. Encode-checked threshold-2
CLI capacity/collision regressions pass. The cache-hint ABI is unchanged.

## Previous delivered work

599e1fdb reuses matching compact shape children (binarytrees18 -8.75%
instructions). b4af7a75 uses bulk matching-width string copies; c09c0072 fixes
the allocation census. 6d776587 fits four properties in initial compact storage;
1ccdec2e skips empty growth copies. Four-field objects retain 80 vs 88 bytes.

bc073142 scans literal width four UTF-16 units at a time; b5b6215f reuses physical
GC padding for short string appends; 31e3a34e reuses odd large-literal padding.
Prior isolated Splay/PdfJS improvements were 1.456%/0.598%. A 64-unit builder
performs 71/73 allocations vs 126/128, strings enabled/disabled. 10,000 builders
fall 1,286,556 -> 736,556 allocations, unchanged live bytes. Seven-field objects
plus append fall 2 -> 1 backing allocations and 120 -> 96 retained bytes.
Historical full matrix, release checks and Zoo scores are in runtime-perf.md.

The prior bounded StaticString wrapper cache was discarded: linked units already
pool hot literals, so allocation reduction did not improve linked Splay and the
page regressed 5.82%. No such cache is delivered.

## Remaining costs and limitations

Linear-memory UTF-16 to GC-array copies retain per-unit bounds/address checks;
previous unrolling lost 1–3% on short copies. No Wasmtime edits in this lane.
Inline two-field values could remove a 24-byte backing per binarytrees node,
but need a joint object-access/layout design. Extending shaped literals beyond
six fields is still open. No merge/rebase, stash or push this session.
QuickJS preparation/page RSS and fault gaps remain; the overnight goal is not
yet achieved. Wall scores on this shared host require quiet-core measurements.
