# Compact preparation relocations

Branch `agent/prep-wall`; session parent `6c431a53` (merged `test262/trunk`
first), including the independently gated `93ed78a2` discovery-walk change.
Main measurement reference: supplied `9ac4339f` probe and CLI, copied from
`/data/ferro-agents/probes/{tier0_prepare,ferroscript}-main` before measurement.

## Cost and implementation

Fresh frame-pointer library/probe attribution on the session parent, CPU 19,
`perf record -e page-faults:u -c 1 --call-graph fp --user-callchains`:
15,658 acknowledged preparation-window faults; no lost samples. Placement
itself accounted for 694 leaf faults. Disassembly of the largest placement
sites identifies writes to 16-byte `(usize, u32)` relocation records. The
required guest data copy accounted for another 1,129 faults. Dependency frames
are incomplete in this library-only frame-pointer build; the raw stacks and
summary preserve unattributed copies rather than assigning them speculatively.
Artifacts: `target/sys-fault/current-base-{window,process}.{data,stacks,tsv}`.

`DataRelocations` now stores ordinary records in one `u32`: the low 30 bits
hold the byte address and the high two bits select masks 0, 0x80000000, 1 or 2.
Addresses at/above 1 GiB and unknown masks promote once to the original
`Vec<(usize, u32)>`. Wide values remain intact for existing encoder errors.
Iteration decodes by value without allocating a wide copy; equality compares
logical records. Existing exact reservations and record ordering are preserved.

Base.js has 174,130 records, with capacity exactly equal to length. On this
64-bit host their storage falls 2,786,080 -> 696,520 bytes (minus 2,089,560).
The wrapper adds eight fixed bytes per module. There are no per-record
allocations, new caches, source copies, roots, host/Wasm crossings, or retained
compiler tables. Promotion briefly overlaps old/new storage once in a large
or unsupported-mask request; the compact allocation is then dropped.

The link/cache format is byte-identical, so its identity does not change.
Base output remains 1,474,466 Wasm bytes and 4,096 native-text bytes. The
vendored compiler IR field changes from a Vec to DataRelocations; embedding
and JavaScript APIs are unchanged. Out-of-tree direct users of that IR field
would need its value iterator or `.into()` for Vec assignment.

## Measurements

Final measurements: `target/sys-fault/clean/`. Earlier local comparisons
outside that directory retained frame-pointer attributes in the baseline and
are discarded. Both final release probes use matching ordinary prologues.
CPU 19, shared flock, one compiler/Rayon thread. Every phase began after three
low-load seconds on CPU 19 and sibling 3, but sibling activity returned during
runs (phase means 8–19%, maxima 19–35%). **Timing is noisy; no latency win is
established.** Rust compilation is outside all measurement windows.

Five interleaved Bowser preparation-window medians, isolated against the
session parent (instructions add 0.085% / 0.080%):

| Source | Instructions before / final | Cycles before / final | Faults before / final |
| --- | ---: | ---: | ---: |
| base.js | 837,443,687 / 838,155,253 | 696,519,641 / 747,002,559 | 15,607 / 14,975 |
| typescript.js | 1,289,440,465 / 1,290,472,655 | 959,558,704 / 950,139,364 | 19,863 / 19,157 |

Against supplied main, Bowser instructions are 845,686,093 -> 838,218,266 and
1,293,088,013 -> 1,290,397,203; faults 15,609 -> 14,975 and 19,883 -> 19,159.
These totals include inherited discovery/trunk changes. CLI-config preparation
also reduces faults (base 15,611 -> 15,025; TypeScript 19,814 -> 19,162).
Wasm lengths stay 1,474,466 / 1,936,529; native text stays 4 KiB.

Nine interleaved whole-process probe samples (RSS is the least, CPU/faults
medians). Requested-byte savings do **not** produce a lower process RSS peak:

| Source | RSS KiB before / final | Faults before / final | User ms before / final | Sys ms before / final |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 34,360 / 34,936 | 2,193 / 2,175 | 9.94 / 9.61 | 8.80 / 7.27 |
| base.js | 80,456 / 80,772 | 19,161 / 18,509 | 150.71 / 150.03 | 40.81 / 42.96 |
| typescript.js | 105,352 / 105,408 | 26,316 / 25,782 | 251.97 / 243.68 | 63.73 / 64.75 |

Same-harness `vs-quickjs.py`, 11 samples, candidate / QuickJS-NG:

| Source | Wall ms | User ms | Sys ms | RSS MiB | Faults |
| --- | ---: | ---: | ---: | ---: | ---: |
| base.js | 173.19 / 167.70 | 129.86 / 143.84 | 38.96 / 19.90 | 79.91 / 34.96 | 18,461 / 8,603 |
| typescript.js | 261.54 / 249.09 | 203.71 / 212.48 | 55.79 / 37.77 | 103.97 / 66.19 | 25,745 / 16,639 |
| page | 200.89 / 177.56 | 159.86 / 158.51 | 41.76 / 18.80 | 64.85 / 35.05 | 17,202 / 8,652 |

Eleven alternating parent/final page samples: faults 17,108 -> 17,183 (+0.44%);
RSS 66,644 -> 65,400 KiB; user 170.57 -> 167.60 ms; sys 40.55 -> 40.79 ms;
wall 212.59 -> 221.76 ms (sibling mean 15.3%). Thus the glibc probe fault win
does not generalize to fewer jemalloc CLI page faults. The sys-time target
(QuickJS-NG plus 5 ms) is **not achieved**.

A final targeted run accepts only whole processes with sibling activity <=5.1%
(and low CPU/sibling activity before launch), seven accepted samples per cell.
Base attempts parent/final/Q: 65/56/66; page: 18/26/35. Raw samples and loads:
`clean/quiet-target/results.json`. Parent / final / QuickJS-NG medians:

| Case | Wall ms | User ms | Sys ms | RSS KiB | Faults |
| --- | ---: | ---: | ---: | ---: | ---: |
| base | 182.97 / 178.43 / 165.03 | 137.68 / 135.79 / 146.19 | 42.75 / 39.95 / 17.95 | 80,984 / 78,704 / 35,792 | 19,157 / 18,558 / 8,603 |
| page | 199.34 / 199.20 / 180.20 | 156.95 / 157.41 / 160.79 | 39.81 / 36.85 / 22.84 | 66,764 / 65,752 / 35,892 | 17,123 / 17,193 / 8,652 |

This supports a roughly 3 ms sys reduction, below the requested target. RSS
varies across protocols: the quiet subset improves base/page peaks, while the
nine-pair probe run does not. Do not claim a general resident-memory reduction.

## Validation and remaining costs

- Two focused relocation tests pass: all kinds, unaligned words, the 1 GiB
  boundary, logical equality, wide promotion, unknown masks, oversized-address
  errors, and identical compact/wide/legacy section bytes.
- `packed_direct_data_matches_segments` passes across immediate/staged/compact
  packing, nonzero descriptor bases and the full discovery oracle.
- Encode-checked threshold-2 corpus: eight cases, 140 interpreter entries,
  36 native compilations, no failures. Independent infinity corpus: eight cases,
  no regressions. Both shipping/default and unoptimized options are exercised.
  Filters: `tier0-name-indices,tier0-class-discovery,`
  `tier0-named-site-closures,tier0-suspension.js`.
- The first lib invocation misplaced its filter before `--`; its unintended
  concurrent broad run had six cache-test failures, four ENOENT while spawning
  the rebuilding test executable. All six pass in isolated focused reruns after
  builds finish. Corrected focused filters appear after `--`. Logs are under
  `target/sys-fault/test-*.log` and `recheck-*.log`.
- `git diff --check` and `scripts/agents.py check --path .` pass.

Clean baseline/candidate builds use identical release settings. Earlier local
comparisons retained frame-pointer code in the baseline and are discarded.
Final measurements live only under `target/sys-fault/clean/`.
Promotion is outlined cold so ordinary per-record insertion fully inlines.
The final probe has no out-of-line `push` symbol. Probe text/readonly sections
are 52,951,284 -> 52,977,272 bytes (+0.049%); CLI 71,681,283 -> 71,714,083
(+0.046%). Generated script output is unchanged.

Packed raw data still totals 3,874,095 bytes before final assembly into the
4,445,732-byte payload. The 19,232 canonical-name allocations and the guest
payload copy remain. This change targets transient compiler-table pages;
allocation-byte savings alone do not establish a lower process peak or sys CPU.
The base/page sys-time target remains open; the quiet sys improvement does not close the gap.

Integrator Test262 directories: `language/expressions/function` and
`language/statements/class`. No checkpoint gates, full corpora or full Test262
were run by this lane.

Next candidate: the existing wire relocation payload is 174,130 * 8 = 1,393,040
bytes, 94.5% of base.js's 1,474,466-byte Wasm. Investigate a compact versioned
wire section with a full-width fallback; that would require a fresh lazy-cache
identity and old-section decoder coverage. The current change deliberately
keeps the wire format. Rebuild tarnik-ast with frame pointers before assigning
the remaining 1,825 unattributed memmove faults to particular staging copies.
