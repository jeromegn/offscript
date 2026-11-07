# Compact canonical-name placement keys

Branch `agent/prep-wall`, based on landed `38c6087a`.

## Deliverables and cost model

`db8180e3` initializes the new classic-script Request fields in script_units.
All three tests pass. `6961db60` repairs the three equivalent constructors in
`tests/conformance.rs`; its structured-error test passes (other cases filtered).

Direct data-only preparation now opts into a private boxed-slice name index.
Its entries occupy 24 bytes instead of the general Vec-keyed map's 32 bytes on
64-bit hosts. Names already arrive with exact-size byte allocations; boxing
transfers ownership. Finalization converts boxes back into the existing Vec
name directory without copying their bytes. Ordering, duplicate lookup, empty
names, literal bytes, offsets, relocations, wire format and cache identity stay
unchanged. The general/native map and existing staged/immediate APIs remain.

The map lives for one preparation and is consumed at final packing. There is
no new cache, source copy, conversion buffer or host/Wasm crossing. Compact
lookup adds a predictable optional-index branch; ordinary/native modules keep
the previous map. An explicitly supplied oversized Vec may shrink when boxed;
the direct emitter uses exact-size borrowed-byte insertion.

Base.js has 19,232 name entries at capacity 28,672 (32,768 allocated buckets):
the bucket payload falls by 262,144 bytes. TypeScript has 31,862 entries at
capacity 57,344 (65,536 buckets), saving 524,288 bucket bytes. Name allocations,
control bytes, and final directory/payload allocations remain. These layout
savings are not claims of equal RSS reductions.

## Measurements

Release comparisons against `/data/ferro-agents/probes/tier0_prepare-main`
(`38c6087a`), CPU 9, runtime caches warm, scripts cold, one compiler/Rayon
thread. Receipts: `target/packing-frontier/compact-{rss,window}*`. Process wait4
and acknowledged preparation windows are separate runs. Other lanes were active;
instruction counts are stable, but no CPU speedup is established.

Nine alternating process pairs: minimum peak RSS; other columns are medians.

| Script | RSS KiB before → after | Minor faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 35,324 → 35,540 | 2,159 → 2,145 | 7.223 → 6.976 | 6.853 → 6.969 |
| base.js | 81,436 → 81,628 | 19,184 → 19,096 | 125.839 → 123.506 | 38.625 → 37.756 |
| TypeScript | 105,884 → 106,288 | 26,408 → 26,376 | 185.091 → 186.408 | 50.700 → 48.781 |

Seven alternating preparation-window pairs, medians:

| Script/config | Faults before → after | Instructions M | Cycles M |
| --- | ---: | ---: | ---: |
| base / CLI | 15,676 → 15,659 | 845.806 → 845.705 | 574.558 → 575.553 |
| base / Bowser | 15,721 → 15,610 | 845.709 → 845.688 | 563.238 → 568.213 |
| TypeScript / CLI | 19,948 → 19,892 | 1,293.422 → 1,293.265 | 887.988 → 886.195 |
| TypeScript / Bowser | 19,940 → 19,886 | 1,293.475 → 1,293.257 | 895.273 → 889.531 |

RSS is effectively flat (+0.2%/+0.4%). Large-input instructions change less
than 0.02%; final cycles range −0.6% to +0.9%. Warm one-line window faults are
3 → 3 in both configurations. The first seven-pair process series had base
faults 19,165 → 19,095 but TypeScript 26,297 → 26,376; its five-pair window
faults fell for both inputs/configurations. The small process saving is
allocator-sensitive, not evidence of a broad RSS or speed improvement.

Release probe `.text`: 37,318,832 → 37,356,336 bytes (+37,504, +0.10%), reflecting
the additional map specialization. The module also carries optional-index
metadata. Actual diagnostics confirm 24-byte bucket entries and unchanged
name-byte ownership: 516,498 bytes on base, 1,826,706 on TypeScript.

An earlier exact-size early-packing prototype was rejected and removed. Its
five-pair CPU 9 run raised instructions about 2.0%/1.6% on base/TypeScript;
Bowser window faults changed 15,673 -> 15,495 / 19,672 -> 20,321. RSS did not
improve. It is retained only as `early-pack-rejected.patch` and the initial
`rss.json`/`window/` receipts. No benefit is claimed for that prototype.

## Validation and handoff

The packed/segmented oracle passes 48 fixture/mode/id-base combinations,
including both compact and general name indexes, large repeated literal/name
sets, Unicode/lone surrogates, empty names, captures, classes, and named/async/
generator functions. It compares payload bytes, final name directories,
relocations, lazy sites and addresses. General modes also compare public maps;
the opt-in compact API returns names through finalization.

`tests/js/tier0-packed-placement.js` covers more than 64 descriptors, captures,
string coercion and lone-surrogate strings; repeated closure calls exercise
promotion in the encoded tier-0 corpus. The filtered threshold-2 encoded corpus
passes both default/unoptimized cases: 20 interpreter entries, two compilations,
zero failures. The ordinary whole-module regression also passes. `git diff
--check` and `scripts/agents.py check --path .` pass.
No checkpoint, full corpus, Zoo, perf gate or Test262 is run here.

Integrator Test262 directories: `language/expressions/function`,
`language/expressions/class`, `language/literals/string`.

Remaining costs: individual canonical-name allocations and allocator overhead,
final packed byte copying, staged raw buffers, and guest-memory linking.
Eliminating the individual allocations would require an arena/index design and
on-demand owned name materialization; this small change does not establish its
broader performance tradeoffs. Next step: integrator lane-check and merge queue.
