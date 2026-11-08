# Small-script lane: prepare bounded startup wrappers once

Baseline `5792cbbf` merges `test262/trunk` (`058a02f0`) and retains the
previous, still-unlanded lazy-RegExp commit `00a95df0`. This session targets
scheduler's repeated first-call preparation. The 1.2x first-execution target
remains unmet: scheduler first execution is still 3.7x QuickJS-NG.

## Change and cost model

A typical small library is a single immediately invoked function expression
(IIFE) containing cold child functions. Previously preparation summarized the
wrapper, then first entry reparsed and analyzed it, scanning the descendants
again. A baseline diagnostic measured scheduler first execution at 535 us,
including a 314 us wrapper first-call emission.

For scripts up to 64 KiB, the parser retains executable syntax for ordinary
script-level function expressions up to 32 KiB whose bounded suffix suggests
a direct call, `.call`, or `.apply`. It transfers child summaries into the
existing script-local cache. The ordinary parser and semantic checker still
validate the executable wrapper. The emitter checks the actual call AST before
selecting eager bytecode. Arrows, large scripts, comments/unusual suffixes and
unsupported contexts retain their existing general paths. Approximate matches
can do extra parsing, but cannot execute a function during preparation.

The parser reads at most 128 suffix bytes without allocation. Child summaries
move without cloning and retain the existing 32 KiB speculation-window lifetime;
no new cache, source owner or semantic-ID root is introduced. Emitter invocation
bookkeeping is one stack-restored optional byte offset. Large scripts skip callee
inspection. Eager bytecode increases preparation work and unit data for selected
wrappers, avoiding the first-call host crossing, repeat analysis and placement.
The tiered cache identity is bumped to `tier0-stream-startup-invocations-v113`.

## Persistent-realm measurements

B is the matched merged baseline, C this change, Q vendored QuickJS-NG.
Matched Ferro builds use opt-level 3, package `"*"`/`jawsm` opt-level 3,
thin LTO, debug assertions off, features `http-quickjs,test262-cache`, built
only with `scripts/agent-cargo.sh`. Identical DOM/timer/RegExp setup, three
compile-only warmups, nine alternating batches of 64 scripts, CPU 14 under
its measurement lock. No execution warmup, timed I/O or diagnostic tracing.
First execution is timed after preparation. Medians in us; every cell B/C/Q.

| Source | Bytes | Prepare | Steady prepare+run | First prepare+run | First execution |
| --- | ---: | ---: | ---: | ---: | ---: |
| print.js | 10 | 8.3/8.4/0.8 | 9.3/9.2/1.2 | 18.3/17.9/4.1 | 8.0/8.1/3.1 |
| inline-2k.js | 1,997 | 66.1/66.2/29.6 | 79.0/80.5/31.7 | 96.2/96.3/32.8 | 31.9/31.3/4.0 |
| inline-5k.js | 4,727 | 130.9/127.9/68.3 | 152.9/152.4/72.7 | 170.9/175.0/79.6 | 46.7/46.1/10.4 |
| inline1.js | 116,974 | 935.7/936.2/1699.9 | 1052.6/1064.3/1704.7 | 1083.4/1128.1/1796.5 | 152.9/147.9/91.8 |
| spf.js | 38,482 | 1487.1/1476.5/2190.1 | 1631.2/1648.1/2236.0 | 1998.0/2019.3/2281.3 | 500.3/504.8/145.6 |
| scheduler.js | 8,197 | 257.8/350.7/392.1 | 339.8/407.6/414.9 | 761.1/580.1/476.8 | 491.5/211.2/56.9 |
| network.js | 14,351 | 559.2/552.5/763.9 | 647.8/648.2/767.6 | 862.2/853.9/836.6 | 276.5/285.2/84.8 |
| inline0-innertube_context.js | 2,082 | 37.0/36.6/23.8 | 42.7/42.4/25.6 | 62.2/67.0/26.8 | 21.8/24.2/3.3 |
| inline0-window.js | 101 | 11.1/11.3/1.7 | 12.3/12.3/2.0 | 26.7/26.2/2.7 | 13.1/12.9/0.9 |

Scheduler first execution falls 57.0%, first prepare+run 23.8%. Preparation
alone rises 36.0%; repeated prepare+run rises 19.9%. This is a once-per-script
startup tradeoff. No compile-only or repeated-startup improvement is claimed.
Network and SPF first-execution instructions change by under 0.05%.

Seven-run scheduler control with zero compile warmups: first prepare+run
1030.5/848.0/592.3 us, first execution 502.9/302.6/57.6 us. The total benefit
persists without compiling this source beforehand. Seven fresh-realm,
prewarmed-bytecode runs: execution 135.2/111.1/56.0 us. This is a diagnostic
control, not a cold-start result; the interpreter/placement floor still needs work.

Seven alternating first-call counter triples; instructions/cycles/faults B/C:

| Scheduler window | Instructions | Cycles | Faults |
| --- | ---: | ---: | ---: |
| First execution | 3,631,819 / 1,520,327 (-58.1%) | 2,269,492 / 1,055,646 | 11 / 3 |
| First prepare+run | 6,252,922 / 4,782,751 (-23.5%) | 3,602,669 / 2,763,537 | 19 / 11 |

## Memory, large scripts and fixed cost

After 64 scheduler preparations, guest linear memory B/C ends at 1024/1344 KiB;
after 64 prepare+run iterations, 1536/1472 KiB. Every batch starts at 640 KiB.
Eager unused preparations retain 320 KiB more; executed preparations retain
64 KiB less. All other fixtures/modes have identical primary-memory ranges.
These ranges exclude host memory and the separate RegExp engine.
The scheduler Bowser probe's Wasm unit grows 1035 -> 1503 bytes; native text
stays 4096. Additional bytecode storage is reflected in the guest ranges above.

Seven interleaved process measurements, least peak RSS KiB / median faults B/C:
print 30152/29916 / 1804/1816; scheduler 30664/30532 / 1855/1871;
base 60208/60420 / 10246/10205; TypeScript 83580/83472 / 18111/18117.
All RSS changes are below the host's ~3 MiB noise floor; no RSS saving is claimed.
Three matched Bowser preparation counter pairs: base 915,460,087/915,507,343
instructions (+0.005%); TypeScript 1,404,761,602/1,404,970,804 (+0.015%).
Their unit bytes are unchanged at 285282/355904 in both CLI and Bowser configs.
CLI text grows 5312 bytes (+0.007%), data 72, BSS 2872; inline probe text
1120 (+0.002%), data 72, BSS 2744. No shared runtime format changes.

Provided main probe/CLI still resolve to older `52039e5e`; comparisons include
trunk and build differences, not just this patch. Seven-run main/C RSS KiB:
print 32496/32556, base 62184/62636, TypeScript 85936/85720; faults
1719/1750, 10231/10144, 18390/18056. Bowser instructions main/C:
base 895,547,366/915,518,725; TypeScript 1,351,582,832/1,405,129,409.
`vs-quickjs.py` candidate/Q wall seconds: print .014/.002, base .137/.166,
TypeScript .239/.250, page .162/.181. Main page .175 s; matched baseline
.164 s. These separate process runs do not establish a causal page-time gain.
Candidate/Q least RSS MB: print 31.6/3.5, base 61.3/35.0,
TypeScript 81.4/66.2, page 66.7/35.0; faults 1744/259, 10196/8631,
18111/16666, 11830/8677. Memory remains the broader gap.

## Correctness and handoff

- Independent corpus at inf: four selected files, both compiler settings,
  8/8 cases, zero native compilation or regressions on the final build.
- Encode-checked corpus at 2: same 8/8, 136 interpreter entries, 42 native
  compilations, zero failures.
- New startup regression with AST summaries and statement regions together:
  2/2 independent cases pass at inf, zero native compilation. Ran the already
  agent-built test binary under the shared unit lock and 8 GiB scope after
  cancelling its redundant queued Cargo admission.
- Native CLI `--link whole` and `--link runtime`: exact expected stdout.
- Test262 `language/expressions/function` and `language/expressions/call`:
  651/655 variants pass with optional optimization off, then 651/655 on.
  All four failures are the same sloppy tail-call stack overflows on the
  matched baseline in both settings; no passing variant regressed.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Gate the two Test262 directories above. The branch also retains `00a95df0`;
its relevant directories remain `language/literals/regexp` and
`built-ins/RegExp/prototype/exec` (638/638 in both settings last session).
Next: profile scheduler's 111 us prewarmed fresh-realm execution against
QuickJS's 56 us. A diagnostic still sees seven first-call bodies, 93 us of
translation and 17 us of linking. Reusing their validated scope facts is a
candidate, but eliminating those cold costs alone cannot reach the 1.2x target.
Further eager expansion needs to account for the measured preparation and
retained-data tradeoffs rather than shifting more work blindly.

Evidence: `target/inline-session/` holds matched binaries, build/check logs,
`screen-initial/`, full comparison/counter/resource receipts and driver scripts.
Candidate Test262 reports are `20261108T081326.224386190Z` (off) and
`20261108T081343.111180027Z` (on); matched-baseline failures are
`20261108T081429.338858052Z` and `20261108T081439.011715240Z`.
