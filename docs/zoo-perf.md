# Zoo performance lane

Current session base `1fa5910c`. The requested eval-only tier 0 flag is already
implemented in `56a18f52`, with guarded arena reuse in `074140e1` and independent
script-threshold handling in `2450964a`. Defaults remain unchanged. This session
validates that policy against the integrated release build and completes its
measurement handoff. `4309981f` adds an independent eval-only heat control;
`23740c5d` records the integrated release measurements. No Test262, merges,
pushes or protected-file edits.

## Eval-only tier 0

Use `ferroscript run --eval-tier0 file.js` or `FERROSCRIPT_EVAL_TIER0=1`.
Supported direct/indirect eval and all Function-constructor kinds begin in the
interpreter; hot bodies use bounded background workers. Ordinary scripts stay
on their selected native policy. Strictness, caller scope/arguments and source
reflection retain the existing dynamic compiler protocol; unsupported bodies
keep their native fallback. `FERROSCRIPT_EVAL_TIER_THRESHOLD=2|32|inf|0` tunes
dynamic code without selecting interpretation for ordinary scripts. The old
`FERROSCRIPT_TIER_THRESHOLD` retains its global forcing behavior.
[Contract](eval-tier0-policy.md).

Own current release SHA-256:
`5a2c2a3349ee3ed71004ffe38fe67f4367cb7b38461265da6bde5dc4f80d9a43`.
Runtime primed untimed per binary/configuration. Cold means empty unit caches
with a ready runtime; warm adds cached units. One compiler/worker. Counts use
CPU 24, scores CPU 15 under both host locks; host is shared. Three interleaved
repetitions. Full protocol, raw-file locations and limitations:
[release validation](zoo-eval-tier0-validation.md).

| Current release | Eager cold / warm | Flag cold / warm | QuickJS cold / warm |
| --- | ---: | ---: | ---: |
| CodeLoad score | 279 / 334 | 2964 / 3632 | 14455 / 18298 |
| Fixed Closure+jQuery net G instructions | 5.2555 / 5.2949 | 0.2388 / 0.2775 | 0.1072 / 0.1072 |
| Fixed pair peak MiB | 94.26 / 102.52 | 60.48 / 57.73 | 4.71 / 4.75 |
| Fixed pair minor faults | 18444 / 18498 | 6828 / 6045 | 637 / 638 |
| Page G instructions | 1.153861 / 0.343416 | 1.153885 / 0.338619 | 1.788619 / 1.788641 |
| Startup M instructions | 101.374 / 26.335 | 101.425 / 26.349 | 2.091 / 2.091 |
| JSON/template G instructions | 5.021471 / 4.921851 | 0.247228 / 0.113416 | 0.066730 / 0.066732 |

CodeLoad score improves **10.62x / 10.87x** and fixed instructions fall
**95.46% / 94.76%**, still **2.23x / 2.59x QuickJS**. Page faults and private
memory establish no policy-related change; startup instructions add about
0.05%. JSON/template instructions fall 95–98%. Do not pool adaptive Zoo score
memory with the fixed-pair memory samples. No small-script RSS win is claimed.

All 17 scores finish. Other-16 flag/eager geometric means: **1.015 cold /
0.977 warm**; native-only wall scores vary materially. Estimated all-17 ratios
versus QuickJS are **1.133 -> 1.320 cold**, **1.197 -> 1.347 warm**. Twelve
fixed one-pass inputs add at most 0.029% instructions, but Gameboy adds
**2.216%** and zlib **14.082%**. Shared-cache controls reproduce Gameboy's cost.
[Complete scores, instructions and counterexample memory](zoo-eval-tier0-results.md).

Current main probe **3759cba8** has native CodeLoad/page/startup/JSON baselines
within 0.08% of this build. Six fixed Zoo gate-style drivers are 0.5–6.8% below
that main's instructions, including other integrated runtime work. Selecting
the flag leaves all twelve measured native Wasm artifacts byte-identical.

Correctness: focused policy and dynamic-unit retention Rust tests pass;
whole-module JS **8/8**; encode-checked threshold-2 corpus **14 cases / 88
entries / 21 compilations**; linked inf corpus **14 cases / 2459 entries / zero
compilations**. Independent eval-only thresholds 2 and inf pass **14/14 release
CLI semantic cases**, including native callers; zero and invalid-value checks
also pass. Test State layout remains 768 bytes.

The policy adds no source cache/copy. Its optional threshold occupies four bytes
in Store state. Existing bounded expression caching, worker queues and dynamic
unit census retain their lifetimes; escaped closures keep their source/scope.
Remaining costs include parsing, names, bytecode/dispatch, unsupported native
bodies and promotion; active loops have no OSR. Keep defaults unchanged while
a separate user decision. The default 1000 is a real tradeoff: lowering it to
32 raises fixed CodeLoad work from **0.278G to 0.420G** without helping Gameboy.
Three paired fresh-release zlib repeats are **137.594G eager / 165.334G
background / 131.139G synchronous**. Synchronous saves 4.69% versus eager,
but its interactive latency tradeoff is unmeasured. The final validation report records repeats and exact settings.
Recommendation: **keep eval tier 0 opt-in**; all-other-workload flatness is not
established. The remaining QuickJS gap and cold promotion costs are next work.

## Earlier standing deliverables

zlib is finite; the original 90-second timeout was insufficient. The fused
integer element-read change `99b19663` saved **3.80%** steady instructions and
**5.14%** faults versus its session baseline; **19.95%** fewer instructions than
frozen main `8b7618cf`. Scores 1296 -> 1431 versus QuickJS 2246; no RSS win was
established. [Detailed study](zoo-zlib-int32.md).

Native-only lazy eval remains available with `FERROSCRIPT_LAZY_EVAL=1
FERROSCRIPT_LAZY_BATCH_BYTES=1`: prior CodeLoad **364 -> 524**, versus QuickJS
19648. It cannot close the gap; it defers native work rather than avoiding it.
[Native lazy release study](zoo-eval-release.md).

The report-only large-program tiering study found tiered/native ratios of
**0.576 Box2D, 0.567 Gameboy, 0.552 MandreelLatency, 0.616 PdfJS**. Dispatch,
next-entry promotion, worker competition and lack of OSR explain the policy
limitations. No ordinary-script tiering change is proposed.
[Evidence and limits](zoo-tiered-losses.md).
