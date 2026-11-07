# Compact unit relocation wire format

Session parent `89a6340b`: merged `test262/trunk` (`910c4b9f`) first and
resolved the identity conflict with `tier0-compact-link-wire-full-check-v107`.
The branch includes `23d24954` (compact relocation IR) and `c44a7683` (v2 wire).
Frozen supplied main binaries resolve to `41c09d51`; main comparisons include
inherited trunk changes and do not isolate the wire format.

## Format and lifetime

`ferroscript.tier0.link.v2` retains two little-endian directory/count words.
Following unsigned LEB128 tokens contain a zigzag signed byte-address delta,
two kind bits (data, tagged data, code, namespace) and a run flag. A flagged
token carries repeat count minus three. Arbitrary order, duplicate addresses,
backward deltas, unaligned operands and full-width u32 addresses survive.
The runtime still reads fixed-width v1 sections. Invalid kinds/addresses,
truncated/overflowing tokens and runs, and duplicate sections are rejected.

The encoder counts then emits directly into the final unit allocation.
The runtime decodes immutable unit bytes while patching the Store's existing
data copy. There are no expanded runtime relocation tables or per-record
allocations/host crossings. Iterator/run state lives for the operation.
`Data` is 32 bytes on this host, versus v1's 24. The separate guest data
payload remains uncompressed and still needs a realm-local mutable copy.

This session replaces the common link-name hash table/output sort with a
byte table for the aligned static-name prefix and a sparse sorted tail for
late literals. Unordered, duplicate, unaligned and sparse name layouts retain
the general hash fallback. Empty uses allocate nothing. Byte-table capacity
is bounded by 1 MiB and eight bytes per input name; the tail is input-bounded,
and all scratch dies in `append`. No cache or additional long-lived roots.
Base uses 64,262 byte-table bytes and 3,908 used sparse-tail records, versus
a hash table for all 19,232 names previously. This is scratch accounting,
not proof of an RSS reduction; tail buckets/capacity also contribute.
The name custom-section bytes and ordering are unchanged.

## Measurements

Artifacts: `target/prep-next/`. Release builds use `agent-cargo.sh rustc`.
All tools use the shared CPU measurement flock and one compiler/Rayon thread.
Runtime/native compilation is outside preparation counter windows.

Five interleaved Bowser preparation-window medians, supplied main / final:

| Source | Unit Wasm bytes | Instructions | Window faults |
| --- | ---: | ---: | ---: |
| base.js | 1,474,466 / 285,280 (-80.7%) | 853,273,202 / 868,866,128 (+1.83%) | 15,654 / 14,703 |
| typescript.js | 1,936,529 / 355,897 (-81.6%) | 1,297,128,777 / 1,319,041,078 (+1.69%) | 19,797 / 18,724 |

Native unit text stays 4,096 bytes. These windows had substantial sibling
load (47.6% mean); instruction/byte counts are useful, but their cycles do
not establish a speedup. `prepare/results.json` retains raw counters.

The isolated parent/final comparison (`isolated/results.json`, five pairs)
keeps the v2 wire and inherited trunk changes constant. Bowser link-encoding
instructions fall 26,876,071 -> 23,700,766 (-11.8%) for base and
35,338,796 -> 32,675,657 (-7.5%) for TypeScript. Whole preparation falls
870,681,914 -> 868,852,755 (-0.21%) and
1,320,531,478 -> 1,319,078,116 (-0.11%). Window faults change
14,614 -> 14,678 and 18,705 -> 18,728: no fault or RSS win is attributed to
this small name-table change. Sibling load was 62.1%; discard cycle timings.

The reported `23d24954` RSS gate failure did not repeat in either seven-pair
`rss-measure.py` run. Initial base minimum RSS: main 75,276 / merged parent
75,756 KiB (+0.6%). Final base: 76,268 / 74,748 KiB (-2.0%); TypeScript:
100,760 / 99,460 KiB (-1.3%). Final median process faults: base
19,086 / 18,152; TypeScript 26,293 / 25,196. These RSS changes are within
host noise; they do not establish a general RSS improvement. Final RSS
cohort sibling load was 10%, so its CPU timings are not used.

`vs-quickjs.py`, seven samples, final / QuickJS (`vsq-candidate/`), CPU 19;
mean sibling load 1.1%:

| Case | Wall ms | RSS KiB (least) | Faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| base.js | 144.86 / 145.72 | 73,876 / 35,796 | 18,211 / 8,602 | 109.93 / 127.44 | 34.87 / 16.91 |
| typescript.js | 225.58 / 214.36 | 98,432 / 67,804 | 25,229 / 16,638 | 173.86 / 183.78 | 43.75 / 30.81 |
| page | 159.97 / 151.03 | 66,476 / 35,948 | 16,694 / 8,651 | 126.14 / 136.22 | 36.69 / 15.92 |

A stricter interleaved retry (`quiet/results.json`) required <=5.1% sibling
activity before/during each process and process CPU >=95% of elapsed time.
After about six minutes it had no accepted base samples and only one sample
in several other cells; competing gates prevented a complete cohort. Those
partial timings are discarded. The quiet head-to-head cohort above supports
the remaining gap: sys exceeds QuickJS plus 5 ms by 12.96 ms for base and
15.78 ms for page. No sys-time improvement over main is claimed.

Main/final ELF `.text + .rodata`: probe 47,202,928 / 47,245,168 bytes
(+0.089%); CLI 60,244,832 / 60,360,736 (+0.192%), including inherited changes.

## Validation and next step

- Five relocation unit tests pass on final source. Coverage includes v1/v2
  logical/linking equivalence, all kinds, irregular/full-width addresses,
  run compression, compact/wide IR equality, and malformed records.
- Name-section bytes match the legacy encoder for dense prefixes with sparse
  tails, unused gaps, mixed key/value uses, unordered/unaligned/duplicate and
  high addresses; all are part of the focused unit selection.
- Encode-checked threshold-2 corpus: 14 cases, 196 interpreter entries,
  66 native compilations, zero failures (default and unoptimized).
- Independent infinity corpus: 14 cases, zero regressions, zero heat
  promotions, first-use native contexts or first-call native bodies.
- Filters: `tier0-name-indices,tier0-class-discovery,tier0-named-site-closures,`
  `tier0-suspension.js` and `tier0-linked-units.js,`
  `tier0-direct-tagged-templates.js,tier0-direct-regexp-literals.js`.
- Packed data/segment equivalence and independent native relocation/reflection
  tests pass. `git diff --check` and `scripts/agents.py check --path .` pass.
- No checkpoint gates, full corpora, full lib suite or Test262 run in this lane.
  Integrator should run the normal lane gates and full lib checks.

Integrator Test262 directories: `language/expressions/function`,
`language/statements/class`, `language/expressions/template-literal`.
The sys-time target is not achieved. The wire-byte reduction is substantial,
but the guest data, frontend working set and fixed runtime mappings still
cause most process faults. Next: fresh fault-site attribution after v2 and
trunk's arena changes, then target a measured copy/allocation owner. Do not
infer that further wire packing alone can remove the remaining sys gap.
