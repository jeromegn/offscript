# Zoo performance lane

Session base `06762ea7`. Commits: `0ad1ea82` (release lazy-eval study),
`334bb4a7` (fast frozen-function override hashing), `cb0a54cc` (tiered report),
plus the final measurement handoff. No execution-policy defaults or unit format changed; no Test262 run.

## Result and operation

Use `FERROSCRIPT_LAZY_EVAL=1 FERROSCRIPT_LAZY_BATCH_BYTES=1` without `--lazy`.
Eval roots/IIFEs remain native and eager; eligible children compile on first
call. Function constructors, caller-private/with contexts and excluded bodies
stay eager. Ordinary `--lazy` alone does not defer dynamic bodies. Tiered dynamic
compilation takes precedence. Feature contract: [native-lazy-eval.md](native-lazy-eval.md).

The release comparison removes the old handoff's profile mismatch. A private
compiler map now uses the same fast hasher as the function-name index; it
creates no new cache, wrapper, representation or retained root. Matched agent
measurements show 2.58% fewer lazy CodeLoad instructions; release confirms
3.30%, with eager unchanged within noise.
See [zoo-eval-hash.md](zoo-eval-hash.md) and [zoo-eval-release.md](zoo-eval-release.md).

## Fixed Closure+jQuery pair

Runtime and top-level unit caches primed untimed, dynamic requests still miss.
Three interleaved repetitions, one compiler/Rayon thread, CPU 24. Net
instructions subtract a zero-eval driver; whole-process RSS is the least peak,
faults the median. Host is shared; no unquiet wall/cycle claim is made.

| Release CLI | Net instructions, G | Peak MiB | Minor faults |
| --- | ---: | ---: | ---: |
| Frozen main `8b7618cf`, repeat | 5.236302 | 97.5 | 17,415 |
| Before hasher change, eager | 5.188583 | 95.3 | 17,356 |
| Before hasher change, native eval | 3.452481 | 76.3 | 11,072 |
| After hasher change, eager | 5.183025 | 97.4 | 17,364 |
| After hasher change, native eval | 3.338490 | 76.3 | 11,103 |
| Zoo's exact QuickJS-NG, earlier pair study | 0.107204 | 4.7 | 648 |

The isolated hasher change saves **3.30%** lazy instructions and establishes no
memory gain. Final flag off/on saves **35.59% instructions, 21.63% peak RSS,
36.06% faults**. Final flag-on instructions are **36.24% below frozen main**.
The release CLI shrinks 1,472 bytes. Deferral alone was 33.44% in the earlier
study; these are separate effects. Runtime compilation is excluded throughout.

## First-call tradeoff

Five interleaved pre-hasher runs, CPU 14 under both host locks, Date.now millisecond
resolution, diagnostics disabled. Eval creation for an unused 350-operation
body: **37 → 10 ms**; its first call: **0 → 29 ms**. Function constructor
creation/first call stays **25/0 versus 24/0 ms**. First Closure load:
**41 → 28 ms**; first jQuery load: **437 → 331 ms**. Equal fixture results.

## All 17 Zoo scores

Same pre-hasher release CLI, native-eval flag off/on, exact Zoo QuickJS-NG and
transformed inputs. CPU 14, both host measurement locks, three interleaved
repetitions. † pools three extra repeats of a noisy row. Every process
completed: 135 initial runs plus 18 repeats. Medians; host is shared.

| Score | Eager | Native eval | Ratio | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| Richards | 1882 | 1926 | 1.023 | 1190 |
| DeltaBlue | 1988 | 1986 | 0.999 | 1168 |
| Crypto | 2449 | 2513 | 1.026 | 1225 |
| RayTrace | 3891 | 3829 | 0.984 | 2462 |
| EarleyBoyer† | 6337 | 6362 | 1.004 | 2018.5 |
| RegExp | 211 | 207 | 0.981 | 265 |
| Splay | 3349 | 3276 | 0.978 | 2133 |
| SplayLatency | 2787 | 2734 | 0.981 | 4636 |
| NavierStokes | 1507 | 1681 | 1.115 | 1154 |
| PdfJS† | 5517.5 | 5944.5 | 1.077 | 5048.5 |
| Mandreel | 964 | 935 | 0.970 | 955 |
| MandreelLatency | 6517 | 6857 | 1.052 | 5678 |
| Gameboy | 6799 | 6664 | 0.980 | 7239 |
| CodeLoad | 364 | 524 | 1.440 | 19648 |
| Box2D | 4232 | 4683 | 1.107 | 5145 |
| zlib | 1270 | 1568 | 1.235 | 2162 |
| Typescript | 23049 | 22531 | 0.978 | 11634 |

Geometric means: native/eager **1.028 other 16**, **1.049 all 17**. These
noisy scores do not establish a broader policy gain. EarleyBoyer's apparent
1.79 ratio became 1.004 after repeats. Fixed CodeLoad work is stronger evidence.
CodeLoad scores are **364 → 524** (+44%; QuickJS 19,648), still a large loss.
The separate hasher-only pairing scores **372 → 393** (+5.65%, overlapping
ranges); its 3.30% instruction saving is stronger evidence.

zlib is finite: full eager runs take 100–122 s, lazy 97–106 s, QuickJS 69–83 s.
Its score is **1,270 / 1,568 / 2,162**. The original 90-second timeout was
insufficient. Two fixed-work repetitions subtract one compress/decompress call
from two (runtime/top-level caches primed, CPU 27): steady work is **171.518G
eager, 171.562G lazy, 86.515G QuickJS**. Lazy changes this by only +0.026%;
the apparent score gain is not supported as a steady execution gain. Ferro's
remaining core cost is **1.98×** QuickJS. No semantics bug or pathological
growth was established. Raw drivers/counts: `target/zoo-release/zlib-fixed/`.

## Report only: tiered large programs

Separate same-release flag comparison, CPU 14 under both locks, three
interleaved repetitions. Current workers promote in the background at full
native optimization; the historical synchronous/quick explanation is stale.

| Score | Default | Tiered | Tiered/default | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad | 228 | 2348 | 10.298 | 14747 |
| Box2D | 5326 | 3069 | 0.576 | 4865 |
| Gameboy | 7388 | 4188 | 0.567 | 7994 |
| Mandreel | 645 | 766 | 1.188 | 894 |
| MandreelLatency | 4854 | 2677 | 0.552 | 5343 |
| PdfJS | 6402 | 3942 | 0.616 | 4958 |

Tier 0 pays opcode dispatch until promotion. Back-edges record heat for a
later entry; they cannot accelerate an active loop. There is no OSR. Many
source bodies remain bytecode; native workers also compete for the measured
CPU. Mandreel throughput improves in this pairing while latency worsens.
Traces, source references and attribution limits: [zoo-tiered-losses.md](zoo-tiered-losses.md).
No tier policy was changed. Scores across the two series are not interchangeable.

## Checks, costs and next step

- JS regression: **2/2** whole-module configurations; flagged CLI passes with
  one-function/64 KiB batches and binary/text encode checking.
- Runtime metadata/fork-isolation Rust unit test: **1/1**.
- Encode-checked threshold-2 filter: **4/4**, 106 interpreter entries,
  17 compilations. Independent threshold-inf filter: **4/4**, zero regressions.
- Same seeded CodeLoad: **47 units, 347,520 bytes**, identical after removing
  nondeterministic debug-name sections; all code/data/other metadata unchanged.
- Six release Zoo instruction drivers: maximum change **+0.00545%**, all
  twelve setup/run Wasm modules byte-identical. See the hasher report for counts.
- `agents.py check --path .` and whitespace checks pass.

Deferral adds first-call compilation/linking. One live closure can retain an
eval's entire source; canonical names live with the runtime. No steady-RSS
improvement is claimed. The hasher adds no retention and establishes no peak
memory benefit. Function constructors remain eager; repeated identical eval
source still has the preexisting tagged-template identity issue.

Native code generation/register allocation remain about 49% of lazy sampled
instructions. The existing single-pass diagnostic reduces lazy instructions
another 20.1%, but is unsupported for untrusted code and remains diagnostic.
Lazy still needs **31.1 times** QuickJS's instructions after the hasher win.
The large next experiment must avoid native compilation of short-lived bodies
or reduce native module/ABI work. Interpretation/tiering defaults require a
user decision; they remain unchanged.

Raw data and scripts: `target/zoo-release/`; previous agent-profile experiment:
`target/zoo-native-lazy/`. Own release build uses the unchanged wrapper's
`rustc --release` passthrough, bounded by the host build pool and 4 GiB scope.
No merges, pushes, protected-file edits or script/profile overrides were made.
