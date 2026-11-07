# Validate compact relocation runs without expansion

Branch `agent/prep-wall`; session base `fc711815` after the required merge
of `test262/trunk`. The previous single-pass writer is already on trunk.
This session reduces validation instructions. Full recovery of the earlier
encoding regression and the sys-time target remain unfinished.

## Change and cost model

Validation previously expanded every stride run into individual records. It
now validates the first and last operand, using checked endpoint arithmetic.
Constant-stride addresses are monotone, so endpoint bounds imply bounds for
all intervening addresses. Negative addresses, u32 overflow and even an i64
product overflow are rejected. This also bounds validation of a maliciously
large encoded run by its encoded size, rather than its expanded record count.
Legacy records retain their ordinary checks.

The changed path allocates nothing. It adds no caches, retained roots,
host/Wasm crossings or payload copies. The wire bytes and cache format are
unchanged; identity remains `tier0-fused-link-wire-v109`. Input relocations,
output reservation and lifetime are unchanged. Relocation during linking
still expands and patches every operand; guest-data copies remain.

A packed-word stride writer was tried, measured and discarded: encoding
instructions increased from 12.95M to 14.45M on base.js, despite a small
combined total win from validation. The final writer is identical to trunk.
The discarded experiment's receipts are under `target/prep-runs/`; final
measurements and binaries are exclusively under `target/prep-validate/`.

## Measurements

Release probe and CLI built with `scripts/agent-cargo.sh rustc --profile release`.
Quiet samples use CPU 14 and the shared `.measure-cpu-14.lock`, single compiler
and Rayon threads. The scratch wrapper accepts samples only with <=5% sibling
CPU activity and waits for idle cores before starting. Rejected page samples
restore the original cold cache-file set. These checks do not remove host
frequency/allocator variation; no wall-time improvement is claimed.

Five interleaved preparation-window medians, session trunk -> candidate:

| Bowser source | Instructions | Cycles | Window faults | Unit Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| base.js | 863,289,578 -> 861,634,520 (-0.192%) | 612,988,732 -> 596,636,111 | 14,437 -> 14,384 | 285,282 -> 285,282 |
| typescript.js | 1,312,081,868 -> 1,309,326,282 (-0.210%) | 982,708,465 -> 994,401,603 | 18,690 -> 18,689 | 355,899 -> 355,899 |

Against the supplied main probe (three medians), Bowser instructions:
base.js: 872,180,833 -> 861,559,460 (-1.22%).
typescript.js: 1,323,359,893 -> 1,309,198,964 (-1.07%).
That comparison includes the earlier single-pass writer and intervening trunk
changes; attribute only the matched-trunk delta above to this session.

Seven interleaved whole-process samples, session trunk -> candidate:

| Source | Least RSS KiB | Faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: |
| warm.js | 33,992 -> 33,396 | 2,134 -> 2,180 | 6.90 -> 7.09 | 7.73 -> 7.69 |
| base.js | 73,844 -> 73,364 | 17,864 -> 17,916 | 129.79 -> 135.17 | 44.13 -> 41.82 |
| typescript.js | 99,368 -> 99,092 | 25,177 -> 25,224 | 214.23 -> 214.88 | 53.82 -> 59.54 |

RSS differences are within documented host noise; no memory gain is claimed.
Process faults rise by about 50, including 46 at the small-script floor.
Sys-time results are mixed. The sys-time target is not met.

Seven accepted head-to-head samples, candidate / QuickJS-NG:

| Source | Wall ms | Least RSS KiB | Faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| prepare base.js | 190.95 / 172.30 | 71,648 / 35,736 | 17,927 / 8,603 | 148.60 / 147.93 | 40.73 / 19.21 |
| prepare typescript.js | 292.02 / 257.51 | 96,992 / 67,796 | 25,231 / 16,638 | 224.93 / 220.84 | 63.75 / 40.70 |
| page (prepare + run) | 202.74 / 176.73 | 66,572 / 35,888 | 16,352 / 8,651 | 160.58 / 154.52 | 36.91 / 18.94 |

Three interleaved phase medians isolate the improvement to linking:

| Bowser source | Link instructions |
| --- | ---: |
| base.js | 33,145,268 -> 31,408,595 (-5.24%) |
| typescript.js | 50,871,954 -> 48,263,637 (-5.13%) |

Encoding is unchanged (base ~12.99M, TypeScript ~19.50M instructions).

Probe `.text + .rodata`: 47,394,672 -> 47,394,608 bytes (-64 bytes).
Whole probe file: 64,831,112 -> 64,836,152 bytes (+0.008%, including
non-runtime sections and padding).
The supplied main CLI page, in a separate seven-sample cohort, measures
197.21 ms wall, 66,140 KiB least RSS, 16,540 faults, 159.22 ms user and
34.49 ms sys. QuickJS controls are 178.98 ms wall and 18.87 ms sys. Cohorts
are not interleaved and main includes earlier trunk differences; do not
attribute a page-time difference to this validation-only patch.
Receipt: `target/prep-runs/main-page/`.

## Validation and handoff

- Seven focused relocation tests pass. New coverage includes valid increasing,
  decreasing and repeated-address runs; endpoints outside payload; huge
  malformed runs; i64 product overflow; and descending addresses before data.
- Encode-checked filtered corpus, threshold 2: ten variants, 92 interpreter
  entries, 42 compilations, zero failures.
- Independent filtered corpus, infinity: ten variants, zero regressions.
- Library suite: 428 passed, zero failures, 21 ignored.
- `git diff --check` and `scripts/agents.py check --path .` pass.
- Filter: `tier0-linked-units,tier0-packed-placement,tier0-name-indices,`
  `tier0-direct-regexp-literals,tier0-direct-tagged-templates`.

No checkpoint gates, full corpora or Test262 were run. Integrator Test262
selection: `language/expressions/function`, `language/statements/class`,
`language/expressions/template-literal`.

Next: fresh fault/copy attribution on current trunk. The historical
`mem-retained/docs/fault-sites.md` capture predates the staged/exact packed-data
allocation fixes, so its growth-copy costs should not be assumed current.
Further wire compression has no demonstrated path to closing the sys-time gap.
