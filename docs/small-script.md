# Small-script lane: lazy validated RegExp literals

Baseline `943a220e` after merging `test262/trunk`. Network and SPF startup
improve; the **1.2x first-execution-only target remains unmet**. Network's
first prepare+run now matches QuickJS-NG. Scheduler remains the largest
relative preparation+execution gap among the real libraries.

## Change and cost model

Network creates eight HTML-parser RegExp literals during initialization but
never matches them in this workload. A fresh-realm control with bytecode
prewarmed still spent 364 us executing network. Sampling that control found
170/211 self samples (80.6%) in the embedded RegExp engine. This is matcher
compilation paid by literal creation, not useful matching during startup.

Tier-zero `Op::RegExp` now creates a record containing validated source,
flags and a zero matcher handle. Its source has already passed
`early_errors::options` with full RegExp grammar validation. Constructors
and legacy/native literal callers keep the original eager validation path.
On the first match, the existing invalid-handle path compiles the matcher
and fills capture count/names. The warm successful-match path is unchanged.
Positive handles evicted from the engine cache use the original recompilation
path and retain their capture metadata. Reflection and per-object lastIndex
still use the original source, flags and separate RegExp objects.

`groups` and `names` become mutable internal fields; their order and widths
are unchanged. Shared literal records materialize once on the single JS
thread. Both the frontend and tiered unit cache identity strings were bumped
for the changed GC type contract. No new cache or source owner is added.
Matcher programs retain the existing 1,024-entry / 2 MiB engine cache bounds;
unused literals avoid those programs, pattern copies and compilation scratch.
The emitted-body cache used by the diagnostic control remains 256 / 4 MiB.

The probe adds `prewarm-bytecode`: execute once in a disposable realm on the
same engine, then measure a fresh realm. Priming never opens perf windows.
JSON acknowledges the control, and the Python driver rejects older probes
which silently ignore it. `INLINE_PROFILE=1` captures existing compiler
phases; printing happens after timing and counter disable. Clean comparisons
remove this variable. Priming borrows the input and drops its realm before
measurement; samples and phase traces have their existing lifetimes.

## Persistent-realm comparison

B=baseline, C=candidate, Q=QuickJS-NG. Matched Ferro builds: opt-level 3,
package `"*"`/`jawsm` opt-level 3, thin LTO, debug assertions off,
features `http-quickjs,test262-cache`, built with `scripts/agent-cargo.sh`.
Inert DOM/timers and regex seed are common setup. Three compile-only warmups;
9 alternating batches of 64 scripts, CPU 15 under its measurement lock.
No execution warmup, diagnostic tracing or timed I/O. Medians in us.
First execution is timed independently after preparation.

| Source | Bytes | Prepare C/Q | Steady prepare+run C/Q | First prepare+run B/C/Q | First execution B/C/Q |
| --- | ---: | ---: | ---: | ---: | ---: |
| print.js | 10 | 8.17/0.81 | 8.98/1.17 | 17.75/17.93/4.13 | 7.85/7.88/3.04 |
| inline-2k.js | 1,997 | 65.77/29.50 | 78.82/31.56 | 99.82/95.56/32.54 | 31.69/30.53/3.99 |
| inline-5k.js | 4,727 | 128.65/68.02 | 149.71/72.82 | 171.36/170.59/78.95 | 48.75/45.16/10.05 |
| inline1.js | 116,974 | 927.91/1670.21 | 1052.55/1669.05 | 1141.75/1081.82/1746.14 | 148.70/146.73/84.76 |
| spf.js | 38,482 | 1456.19/2154.94 | 1624.64/2215.33 | 2274.32/1951.88/2245.80 | 796.66/468.54/136.84 |
| scheduler.js | 8,197 | 253.32/386.55 | 331.38/401.69 | 732.69/737.40/458.89 | 466.72/481.39/53.35 |
| network.js | 14,351 | 541.68/746.03 | 627.08/745.03 | 1110.96/805.38/807.85 | 568.43/255.09/74.67 |
| inline0-innertube_context.js | 2,082 | 35.70/23.04 | 40.98/24.47 | 59.76/60.10/25.57 | 20.08/20.01/3.15 |
| inline0-window.js | 101 | 10.99/1.77 | 11.93/2.02 | 23.43/23.03/2.56 | 10.74/10.35/0.79 |

Network first execution falls 55.1%, SPF 41.2%; their first prepare+run falls
27.5% and 14.2%. Candidate first execution is still about 3.4x Q on both,
9.0x on scheduler and 1.7x on inline1. No tiny-script improvement is claimed.

Seven alternating cold counter triples (one execution per fresh process),
acknowledged perf windows, CPU 15. Instructions/cycles/faults B/C:

| Source | Instructions | Change | Cycles | Faults |
| --- | ---: | ---: | ---: | ---: |
| scheduler.js | 3,631,952 / 3,631,108 | -0.02% | 2,231,620 / 2,219,010 | 14 / 11 |
| network.js | 6,679,205 / 1,655,288 | -75.22% | 2,769,556 / 1,295,349 | 10 / 6 |
| spf.js | 8,212,627 / 3,189,050 | -61.17% | 3,643,973 / 2,257,627 | 27 / 23 |

Used-pattern controls: 10,000 tests, 500 named/indexed capture matches, and a
1 MiB first subject. Instruction changes stay within 0.004%; cycle changes
within 0.8%. Their faults B/C are 2/2, 9/9, 714/715. No material matching
regression is measured. Deferred compilation still pays its ordinary work
when used, with the subject buffer then live; no peak-RSS saving is claimed.
All primary linear-memory before/after ranges match across all nine fixtures,
all modes/batches. These ranges exclude the separate RegExp engine memory.

## Preparation, process memory and size

Matched Bowser preparation (3 counter pairs) instructions B/C:
base 928,138,040 / 928,094,006; TypeScript 1,410,984,803 / 1,411,346,336.
Changes are under 0.03%; unit bytes stay 285,282 and 355,904.
Seven paired process-RSS medians B/C, KiB:
print 32,304/32,572; base 60,800/61,340; TypeScript 84,088/85,292.
Faults: 1,757/1,769; 10,147/10,184; 18,495/18,504.
RSS differences are below the host's ~3 MiB noise floor; no saving is claimed.
CLI text grows 9,380 bytes (+0.012%); probe text 12,076 (+0.023%).
Data is unchanged; CLI BSS falls 576 bytes, probe BSS grows 192.

Provided main probe/CLI resolve to `52039e5e`, older than our matched base.
That comparison includes trunk/build-feature differences and does not isolate
this patch. Main/C RSS medians (7 pairs): print 32,304/32,284 KiB,
base 61,880/62,568; TypeScript 85,908/85,244. Bowser instructions M/C:
base 895,507,020 / 928,127,418; TypeScript 1,351,642,533 / 1,411,081,383.
Candidate `vs-quickjs.py` (7 runs, CPU 15): wall F/Q print .015/.002 s,
base .139/.168, TypeScript .237/.246, page .167/.180. Least RSS MB:
32.7/3.5, 62.5/35.0, 85.8/66.2, 67.1/35.1. Process faults:
1,736/260, 10,167/8,631, 18,437/16,664, 11,847/8,680.
These absolute process numbers are not a causal page-speed or RSS claim.

## Checks and next step

- Filtered independent corpus at inf: three files, both compiler settings,
  6/6 cases, zero native compilation and zero regressions, including 1 MiB
  capture, named groups/indices, replacement, split, matchAll, reflection,
  independent lastIndex, cache eviction, compile(), and early invalid grammar.
- Encode-checked corpus at 2: same 6/6, 32 interpreter entries, 8 native
  compilations, zero failures. Both selections rerun after the large case.
- Test262 `language/literals/regexp` and `built-ins/RegExp/prototype/exec`:
  638/638 variants pass with optional optimization off, then 638/638 on.
- Native CLI `--link whole` and `--link runtime`: both print the exact
  regression output. `scripts/agents.py check --path .` passes.

The attempted `js_regressions` Cargo build hit its 4 GiB scope limit. A
one-job retry began building auxiliary CLI bins and was stopped in favor of
the focused library corpus. No full js_regressions/lib/corpus/checkpoint gate
is claimed. The integrator should gate the two Test262 directories above.

Next: scheduler still pays first-call parser/scope/emitter work. A diagnostic
split before this patch measured about 181 us parsing, 55 us semantics,
30 us catalog and 77 us emission. Semantic capacity hints saved only a few
microseconds and were reverted. Investigate reuse of validated compact scope
facts for called startup factories, with explicit retention bounds. Further
RegExp work will not address scheduler; its prewarmed-code execution is ~109 us.
Sampling used 500,000-cycle periods to avoid throttling into FIFO overhead.

Evidence: `target/inline-execution/` contains `compare-candidate/results.json`,
`counters-candidate.json`, `counters-large.json`, `runtime-profile.json`,
`screen.json`, `{rss,prepare}-matched*`, `{rss,prepare}-candidate-main*`,
`vsq-candidate.log`, `size-candidate.txt`, check/Test262 logs and driver scripts.
