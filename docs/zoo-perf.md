# Zoo performance lane

Session base `4268339b`. Implementation commit **`99b19663`** fuses immediate
integer coercions of element reads. No execution defaults changed; no Test262
run, merges, pushes or protected-file edits. Full method, costs and evidence:
[zoo-zlib-int32.md](zoo-zlib-int32.md). Earlier completed work remains linked below.

## Current zlib result

An adjacent pure `read | 0` uses one unit-local helper, including a direct
integer load for fixed linear typed-array storage. RHS effects, getters,
proxies, other backing stores, floating kinds and mixed BigInts keep correct
fallbacks. No cache, copied payload or retained root is added. Compiler stack
Value layout and the shared runtime are unchanged. Lazy cache identity is bumped.

Runtime and top-level caches primed untimed; two interleaved instruction
repetitions, CPU 24. Steady counts subtract one call from two. Memory is the
whole one-call process, including dynamic compilation: least RSS / median
faults of three repetitions. Standard scores: three interleaved runs, CPU 14
under both host locks. The host is shared; score/RSS variability is material.

| Release CLI | Steady G instructions | Least peak MiB | Minor faults | zlib score |
| --- | ---: | ---: | ---: | ---: |
| Session baseline | 142.247574 | 249.55 | 70,063 | 1296 |
| Candidate | 136.842182 | 257.28 | 66,461 | 1431 |
| Frozen main `8b7618cf` | 170.949809 | 268.24 | 72,203 | 1312 |
| Exact Zoo QuickJS-NG | 86.515051 | 5.95 | 1,144 | 2246 |

The isolated instruction saving is **3.80%**; faults fall **5.14%**. The candidate
is **19.95% below frozen main**, including other changes already in the session
base. It still needs **1.582 times** QuickJS's steady instructions.
RSS ranges are 249.55-275.69 / 257.28-269.91 MiB: **no RSS win established**.
Score ranges before/after are 1007-1600 /
1246-1977; the score difference is weaker evidence than instructions.

The dynamic unit shrinks **1.07%** (845,464 to 836,401 bytes), its serialized
quick native image **0.95%** (5,952,160 to 5,895,376). The host CLI grows
**109,336 bytes / 0.135%**. All twelve modules in the six Zoo instruction
drivers are byte-identical; largest measured increase **0.00010%**.
An unshipped precompiled-runtime helper saved 5.94%; final code keeps the runtime
unchanged. Prototype results are not pooled with the final measurements.

## Correctness and remaining costs

- Whole-module regressions: **8/8**, default and unoptimized.
- Encode-checked threshold 2: **6/6**, 69 interpreter entries, 37 compilations.
- Independently linked threshold inf: **6/6**, zero regressions.
- Encode-checked CLI covers RHS conversion order, typed kinds, both storage
  sizes, offsets, detachment, resizing, shared buffers and general fallbacks.
- `agents.py check --path .` and whitespace checks pass. No Test262 run.

Final sampled whole-call shares: fused element helper **12.98%**, generic
bitwise OR **7.36%**. Receiver/record/index checks, generic Number arithmetic
and native compilation remain. No new roots or payload copies; helpers live
with their unit. Native compilation still makes peak RSS much larger than
QuickJS. Raw data, scripts, binary hashes and profiles: `target/zoo-zlib/final/`
and `target/zoo-zlib/`. All scratch stays in this worktree.

## CodeLoad and opt-in native eval

This change's fixed Closure+jQuery work: eager **5.190041 -> 5.193243G**
(+0.062%), native lazy **3.340665 -> 3.342597G** (+0.058%). Three interleaved
repetitions, CPU 26, primed runtime, setup-only counts subtracted. Eager dynamic
units are byte-identical excluding debug names. Peak RSS is noisy: eager least
98.85/102.23 MiB, lazy 74.75/76.59; no memory improvement is established.

Existing opt-in operation is `FERROSCRIPT_LAZY_EVAL=1
FERROSCRIPT_LAZY_BATCH_BYTES=1`, without `--lazy`. Eval roots/IIFEs stay native
and eager; eligible children compile at first call. Function constructors and
excluded/private/with contexts stay eager. Tiered dynamic compilation takes
precedence. [Feature contract](native-lazy-eval.md).

The prior release study measured CodeLoad **364 -> 524** (+44%; QuickJS 19,648),
still a large loss. Unused 350-operation eval creation **37 -> 10 ms**, its first
call **0 -> 29 ms**; Function creation/first-call stays **25/0 vs 24/0 ms**.
First Closure/jQuery load **41/437 -> 28/331 ms**. Full setup and caveats:
[zoo-eval-release.md](zoo-eval-release.md), [hasher study](zoo-eval-hash.md).

## Prior release flag-off/on study: all 17 scores

These are the earlier pre-hasher three-repetition medians, not this session's
new zlib series. CPU 14 under both locks; dagger rows include extra repeats.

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

Geometric means native/eager: **1.028 other 16**, **1.049 all 17**. EarleyBoyer's
initial noisy gain disappeared on repeat. No broader policy gain is established.
zlib was finite: the original 90-second timeout was insufficient.

## Tiered large programs: report only

Current workers promote in the background at full native optimization. Tier 0
pays opcode dispatch until promotion; back-edges record heat for a later entry
and cannot accelerate an active loop. No OSR. Workers compete for the CPU.
The prior paired release scores give tiered/default **0.576 Box2D, 0.567 Gameboy,
0.552 MandreelLatency, 0.616 PdfJS**; Mandreel throughput improved 1.188 times.
[Measurements, source references and limits](zoo-tiered-losses.md).

CodeLoad's prior profile still puts about 49% of lazy sampled instructions in
native generation/register allocation. Single-pass allocation is diagnostic,
unsupported for untrusted code. Lazy remains about 31 times QuickJS's fixed-pair
instructions. Avoiding native compilation of short-lived bodies remains the
large next experiment; changing interpretation/tiering defaults requires the
user's decision. Those defaults remain unchanged.
