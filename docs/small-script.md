# Small-script lane: first-call metadata

Baseline `c28c5bc0`, after merging `test262/trunk`. One bounded compiler
optimization; the 1.2x QuickJS-NG first-execution target remains unmet.

## Change and cost model

Scheduler makes eight deferred bytecode requests on its first execution.
Each request rebuilt native descriptor capture lists and source coordinates
that the bytecode emitter never reads. A dedicated catalog specialization now
keeps semantic binding/capture flags, arguments analysis, scope ownership and
class context, while omitting descriptor name collection, capture propagation/
sorting, native storage classification and source-position conversion.
The full catalog is a separate compile-time specialization, with no extra
per-reference runtime branch. Native fallback/promotion uses the original
program and its ordinary complete catalog.

The island plan also built a per-body declaration-to-ordinal hash map whose
only remaining consumer checked emptiness. It now records one boolean,
including the parameter/body-environment guard and streamed emitter.

No cache, retained source owner, host/Wasm crossing or serialized unit format
is added. Existing bytecode cache bounds/lifetime are unchanged; no identity
bump is needed. Remaining costs include reparsing, semantic tables, emission,
name encoding and the private bytecode copy/relocation required by each realm.

## Persistent-realm comparison

Matched B=baseline, C=candidate, Q=QuickJS-NG. Both Ferro probes use opt-level 3,
package `"*"`/`jawsm` opt-level 3, thin LTO, debug assertions off, features
`http-quickjs,test262-cache`; built only with `scripts/agent-cargo.sh`.
Same fixtures, inert DOM/timers and regex warmup; three compile-only warmups,
9 alternating batches of 64 scripts, CPU 15 under the host measurement lock.
No timed I/O, `/proc` timing instrumentation or execution warmup. Medians in us.
First execution is independently timed after preparation, so its first-sample
median need not equal the difference of the other two medians.

| Source | Bytes | Prepare C/Q | Steady prepare+run C/Q | First prepare+run B/C/Q | First execution B/C/Q |
| --- | ---: | ---: | ---: | ---: | ---: |
| print.js | 10 | 8.36/0.82 | 9.11/1.21 | 19.24/19.02/4.30 | 9.33/9.56/3.73 |
| inline-2k.js | 1,997 | 66.45/29.79 | 80.28/31.68 | 109.69/107.47/32.79 | 34.51/43.68/3.98 |
| inline-5k.js | 4,727 | 132.62/68.85 | 156.41/73.36 | 187.27/187.30/83.24 | 48.38/50.03/13.32 |
| inline1.js | 116,974 | 962.22/1722.32 | 1115.88/1714.08 | 1133.41/1167.49/1874.09 | 162.48/159.04/100.56 |
| spf.js | 38,482 | 1509.97/2202.33 | 1702.06/2334.22 | 2594.11/2391.53/2347.18 | 910.18/904.19/148.80 |
| scheduler.js | 8,197 | 268.75/399.24 | 344.15/417.64 | 822.27/787.57/477.77 | 538.81/524.68/58.67 |
| network.js | 14,351 | 558.46/767.48 | 653.40/770.95 | 1203.07/1197.81/837.22 | 633.10/626.14/85.32 |
| inline0-innertube_context.js | 2,082 | 36.59/23.56 | 41.88/25.31 | 62.05/62.20/26.66 | 22.07/23.11/3.32 |
| inline0-window.js | 101 | 11.13/1.81 | 12.25/2.09 | 25.19/23.80/2.65 | 11.06/10.94/0.79 |

Scheduler first prepare+run remains 1.65x Q; network 1.43x, SPF 1.02x,
inline1 0.62x. First-execution-only ratios are worse. Tiny-script timing
variation is not a target or claimed win. No broad clock-speed claim is made.

Seven interleaved cold counter pairs using `bench/tier0/prepare-measure.py`'s
acknowledged perf windows (one execution per process, same warmup/setup):

| Source | First instructions B/C | Change | First cycles B/C | First faults B/C |
| --- | ---: | ---: | ---: | ---: |
| scheduler.js | 3,903,610 / 3,631,616 | -6.97% | 2,541,906 / 2,363,006 | 12 / 12 |
| network.js | 6,748,618 / 6,678,762 | -1.04% | 2,980,612 / 2,988,989 | 9 / 10 |
| spf.js | 8,324,680 / 8,211,504 | -1.36% | 4,105,206 / 4,143,084 | 26 / 26 |

Scheduler cycles fall 7.04%; network/SPF cycle differences are noisy and no
cycle win is claimed for them. Preparation counters for these scripts stay
within 0.1%. Linear-memory before/after ranges match across all nine fixtures,
all modes/batches. Native compilation requests remain zero in the scheduler
profile. Separate diagnostic profiling attributed 386 -> 354 us to its eight
translations and 47 -> 55 us to linking; these are not clean latency samples.

Matched large preparation (3 counter pairs, Bowser configuration):

| Source | Total instructions B/C | Emitted unit bytes B/C |
| --- | ---: | ---: |
| base.js | 929,337,270 / 928,093,272 | 285,282 / 285,282 |
| typescript.js | 1,412,277,442 / 1,411,258,702 | 355,904 / 355,904 |

CLI-config preparation likewise improves about 0.1% in instructions. Seven
matched RSS pairs show changes below 0.6 MiB for print/base/TypeScript; no RSS
saving is claimed. Process faults B/C: 1,851/1,819; 10,298/10,187; 18,569/18,510.
Inline probe text grows 31,972 bytes (+0.061%); data falls 192 bytes and BSS
grows 1,024 bytes. The matched CLI text grows 36,568 bytes (+0.047%).

## Default-feature process comparison

Default-feature probe/CLI built separately with the same optimization flags.
Reference probe and CLI resolve to `52039e5e`; this older stock comparison
includes intervening trunk/build differences, so it does not isolate this patch.
Bowser total preparation instructions M/C (3 pairs): base 895,526,708 /
928,153,209 (+3.64%); TypeScript 1,351,765,543 / 1,411,267,104 (+4.40%).
The matched current-base control above instead improves by about 0.1%.
Seven paired RSS medians M/C: print 29,396/29,224 KiB, base 59,164/59,932,
TypeScript 83,040/83,652. No process-memory improvement is claimed.

`vs-quickjs.py`, CPU 15, two 7-run blocks (M=stock main, C=stock candidate,
Q=QuickJS-NG in the candidate block). Wall medians; least RSS, as the tool reports:

| Workload | Wall seconds M/C/Q | Peak RSS MB M/C/Q | Process faults M/C/Q |
| --- | ---: | ---: | ---: |
| prepare print(0) | .014/.015/.003 | 32.4/29.0/3.5 | 1,690/1,840/259 |
| prepare base.js | .143/.140/.169 | 61.3/58.6/35.0 | 10,192/10,225/8,630 |
| prepare typescript.js | .249/.245/.255 | 85.1/81.4/66.2 | 18,389/18,552/16,665 |
| page prepare+run | .176/.181/.210 | 64.2/65.7/35.1 | 11,705/11,757/8,682 |

Q page wall time varied .184-.210 s between blocks; no causal process latency
win is claimed. Matching-feature controls, not these stock comparisons, support
the compiler change. Earlier HTTP-enabled process measurements remain diagnostic.

## Checks and scope

- Deferred unit selection: 7/7 pass, including a full/reduced catalog oracle
  over captures, arguments aliases/shadows, defaults, patterns, Unicode,
  arrows, methods and constructors, in eager/preparsed and strict/sloppy modes.
  It compares relocated bytes, names and creator environments.
- Filtered independent corpus at inf: 12 cases (both compiler settings),
  zero regressions, zero unchanged off failures; asserts no native compilation.
- Filtered encode-checked corpus at 2: 12 cases, 154 interpreter entries,
  66 native compilations, zero failures (both compiler settings).
- Test262 at inf: `language/arguments-object` and
  `annexB/language/function-code`: 619/619 optional passes off, then 619/619 on.
- Default-feature optimized Test262 rerun: the same 619/619 pass.
- `scripts/agents.py check --path .`: passes.

A filter mistakenly passed before `--` started the broader HTTP-enabled lib
selection; it was stopped and corrected. That incomplete run reported failures
in one async-lowering test, two feature-source tests and five HTTP diagnostic/
compatibility tests. They were not baseline-triaged, and no full-lib result is
claimed. Its log is `test-unintended-stopped.log`; focused receipts above are
from the corrected commands. The two feature-source tests also pass in the
previous default-feature unit binary (`check-prior-unit.log`), which is a
different build configuration and does not baseline-triage the HTTP failures. No full corpus or checkpoint gate was run.

Evidence in `target/inline-first-run/`: `compare/{results,fixtures}.json`,
`counters.json`, `prepare-matched/results.json`, `rss-matched.json`, `size.txt`,
`test-deferred.log`, `check-{independent-inf,corpus-2}.log`,
`test262-{unoptimized,optimized,stock-optimized}.log`, `prepare-stock/results.json`,
`rss-stock.json`, `vsq-{stock,main}.log`, build logs and `measure*.sh`/`checks.sh`.

Next: isolate parser vs semantic vs emitter work inside the remaining ~354 us
of scheduler translation. Reusing validated compact scope facts for called
startup factories is the likely larger opportunity; preserve preparation/RSS
bounds and captured-binding layouts. About 120 us also remains outside the
translation/link profile; isolate that execution work separately. This reduction does not
bring first execution near 1.2x Q.
