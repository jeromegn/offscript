# Single-pass compact relocation emission

Branch: `agent/prep-wall`; session base `aa2ba761` after merging
`test262/trunk`. This session recovers preparation work introduced by the v2
relocation encoding. The sys-time target is not yet achieved.

## Change and cost model

The v2 writer encoded every relocation twice: a counting pass, then emission.
Both passes unpacked compact kinds into masks and mapped them back to kinds.
Each emitted varint also checked Vec capacity once per output byte.

The writer now encodes once directly into the final unit Vec. A valid padded
five-byte Wasm section length is patched after emission, avoiding both a
relocation-sized temporary buffer and a final encoded-payload move. Compact
records preserve their existing kind bits; wide records retain address and
mask validation. One- and two-byte varints have direct write paths; longer
values use a six-byte stack buffer and one bulk append. Delta/stride runs,
record order, unaligned operands, all four kinds and the legacy decoder stay
unchanged. Cache identity: `tier0-fused-link-wire-v109`.

The initial output reservation forecasts one byte per input record plus names.
Vec growth handles unusually large deltas; output can retain spare capacity.
No new cache or long-lived side table exists. The original relocation table
still lives until module emission finishes; the guest still requires mutable
independent payload storage. Decoder loops and guest-data copies remain.

## Measurements

Release probe/CLI builds use `scripts/agent-cargo.sh rustc --profile release`.
Artifacts and scripts are under `target/prep-fused/`. The supplied main probe
and CLI resolve to `8d575829`; a second probe built from session base
`aa2ba761` isolates this change from intervening trunk work.

Five quiet preparation-window medians, matched trunk -> candidate, Bowser:

| Source | Instructions | Cycles | Window faults | Unit Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| base.js | 873,928,153 -> 863,302,032 (-1.22%) | 592,285,583 -> 572,342,483 | 14,464 -> 14,437 | 285,280 -> 285,282 |
| typescript.js | 1,325,110,295 -> 1,311,924,396 (-1.00%) | 923,759,959 -> 923,369,530 | 18,684 -> 18,692 | 355,897 -> 355,899 |

Against the supplied main probe, instruction medians are 872,141,369 ->
863,363,710 (-1.01%) and 1,323,330,750 -> 1,311,978,288 (-0.86%). This
comparison also includes intervening trunk changes; its timings are discarded.
The reported ~2% v2 regression is only partly recovered.

Seven quiet interleaved `rss-measure.py` pairs, matched trunk -> candidate:

| Source | Least peak RSS KiB | Process faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 31,972 -> 34,860 | 2,170 -> 2,153 | 8.17 -> 7.58 | 5.85 -> 5.88 |
| base.js | 71,860 -> 74,420 | 17,932 -> 17,891 | 116.65 -> 112.99 | 31.71 -> 32.82 |
| typescript.js | 97,336 -> 99,764 | 25,212 -> 25,196 | 172.09 -> 170.47 | 45.18 -> 40.79 |

RSS differences are within the host's documented ~3 MiB noise; no memory win
or sys-time speedup is claimed. The stable instruction reduction is the win.
Probe `.text + .rodata`: 47,385,840 -> 47,394,672 bytes (+0.019%).

Seven accepted cold head-to-head samples per case, candidate / QuickJS-NG:

| Source | Wall ms | Least RSS KiB | Process faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| base.js | 140.89 / 146.29 | 73,652 / 35,736 | 17,856 / 8,603 | 111.82 / 128.59 | 28.77 / 14.93 |
| typescript.js | 210.86 / 211.05 | 99,080 / 67,720 | 25,198 / 16,638 | 161.84 / 180.29 | 47.81 / 29.02 |
| page | 157.06 / 148.51 | 65,752 / 36,064 | 16,497 / 8,652 | 125.08 / 132.22 | 31.84 / 15.86 |

The supplied main CLI page, in a separate quiet seven-sample cohort, measures
176.56 ms wall, 66,444 KiB least RSS, 16,619 faults, 137.19 ms user and
36.69 ms sys. Candidate values are 157.06 ms, 65,752 KiB, 16,497 faults,
125.08 ms user and 31.84 ms sys. These cohorts are not interleaved, their
QuickJS controls differ (154.00 vs 148.51 ms), and trunk changes intervene;
do not attribute that whole delta to the writer. The main page-only receipt
is `vsq-main-page-quiet/`; an earlier full main retry was stopped while waiting
for quiet preparation samples.

Quiet timings use CPU 18 with the shared measurement flock and single compiler
and Rayon threads. A scratch wrapper calls the original measurement functions,
accepting only samples with <=5% sibling CPU activity and waiting for both
cores to be quiet before starting. Rejected CLI page samples restore the
original cold cache file set before retrying. Raw receipts retain the harness
metrics. Earlier CPU-19 runs had substantial sibling activity and establish
no timing result. The first quiet page retry omitted cold-cache restoration;
its page results are discarded (`vsq-quiet/`).

## Validation and next step

- Final clean library rebuild: 427 passed, zero failures, 21 ignored.
- Encode-checked filtered corpus at threshold 2: ten variants, 92 interpreter entries, 42 compilations, zero failures.
- Independent filtered corpus at infinity: ten variants, zero regressions;
  no heat promotions, first-use native contexts or first-call native bodies.
- Varints match wasm-encoder at every seven-bit boundary through bit 35;
  empty and populated padded sections parse successfully. Existing tests cover
  full-width/unaligned/unordered addresses, runs, kinds, wide fallback, malformed
  records, legacy equality and immutable linking.
- `git diff --check` and `scripts/agents.py check --path .` pass.
- Filter: `tier0-linked-units,tier0-packed-placement,tier0-name-indices,`
  `tier0-direct-regexp-literals,tier0-direct-tagged-templates`.

An overlapping local rebuild left an undefined-symbol incremental artifact;
its caches were moved under `target/prep-fused/old-incremental/`. A clean
rebuild and all final checks above passed.

An initial ignored-test invocation put its filter before `--`, which the agent
wrapper does not forward to the test executable. It ran unrelated ignored
oracles and reported failures; subsequent commands use explicit executable
filters after `--`. No checkpoint gates or full Test262 were run.

Integrator Test262 directories: `language/expressions/function`,
`language/statements/class`, `language/expressions/template-literal`.

Keep instruction recovery separate from the sys-time goal. Fresh attribution
is needed for the remaining guest-data/metadata copies and page faults;
further wire compression alone has no demonstrated path to closing that gap.
