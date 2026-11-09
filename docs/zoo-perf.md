# Zoo performance lane

Current session base `1fa5910c`. The requested eval-only tier 0 flag is already
implemented in `56a18f52`, with guarded arena reuse in `074140e1` and independent
script-threshold handling in `2450964a`. Defaults remain unchanged. This session
validates that policy against the integrated release build and completes its
measurement handoff. No Test262, merges, pushes or protected-file edits.

## Eval-only tier 0

Use `ferroscript run --eval-tier0 file.js` or `FERROSCRIPT_EVAL_TIER0=1`.
Supported direct/indirect eval and all Function-constructor kinds begin in the
interpreter; hot bodies use bounded background workers. Ordinary scripts stay
on their selected native policy. Strictness, caller scope/arguments and source
reflection retain the existing dynamic compiler protocol; unsupported bodies
keep their native fallback. [Contract](eval-tier0-policy.md).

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

Current CLI semantic cases pass at thresholds 2 and inf; the focused Rust test
confirms native ordinary scripts, caller scope/arguments, source reflection,
constructor kinds, real background publication and interpreter-only behavior.
Broader score and focused-corpus results are being consolidated separately.

The policy adds no source cache/copy. Its optional threshold occupies four bytes
in Store state. Existing bounded expression caching, worker queues and dynamic
unit census retain their lifetimes; escaped closures keep their source/scope.
Remaining costs include parsing, names, bytecode/dispatch, unsupported native
bodies and promotion; active loops have no OSR. Keep defaults unchanged while
the broader score evidence accompanies a separate user decision.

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
