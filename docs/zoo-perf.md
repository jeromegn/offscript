# Zoo performance lane

The user approved the dynamic-only default at 06:53 EST on 2026-11-09 via the
integrator note and updated standing brief, superseding the opt-in restriction.
Implementation is `319d010e`; the final measurement commit follows it.

## Default and opt-outs

Supported direct/indirect eval and all Function constructor kinds start in tier
0. Ordinary scripts remain eager. `FERROSCRIPT_EVAL_TIER0=0` or
`run --no-eval-tier0` selects the native opt-out; explicit `--eval-tier0`
overrides the environment. Embedders can select future Stores with
`set_eval_tier0_enabled(false)`; existing `set_eval_tier0()` remains compatible.
Global whole-program tiering retains its existing policy.

One-byte process policy and cached environment selection; one Store-init read.
Worker setup/drain reads the Store's selected policy. No Store field, source
copy, cache or GC root added. Unit format remains v19. CLI uses managed workers;
embedding hosts retain their queue/worker setup window and synchronous fallback.
`FERROSCRIPT_TIER_ASYNC=1` auto-configures embedding workers. Explicit enables
retain their old auto-worker behavior. Workers/queues remain bounded and lazy.

An initial default patch collided with explicit embedding worker setup and
synchronous-promotion checks. Fixed before committing. Native import replay
keeps explicit native-path coverage; data-expression tests cover the new default.
Full library: **474 passed**, 22 ignored, zero failures. Release CLI body traces
and result checks verify default, env opt-out, CLI/env precedence and last flag
wins. Checked threshold 2: 8 cases, 107 entries, 42 compiles; independently linked
inf: 8 cases, 880 entries, no compiles. No Test262 run. Twelve ordinary Zoo Wasm
artifacts are byte-identical to the frozen prior release.

## Release measurements

[Default validation](zoo-eval-default.md),
[machine receipt](benchmarks/zoo-eval-default.json), raw `target/zoo-eval-default/`.
All exact runtimes/shared engines primed untimed. Cold empties units; warm adds
units. One compiler/worker. Counts CPU24; scores/wall CPU15 under both locks;
RSS CPU28, private CPU26. Host shared. Three repeated fixed/targeted samples;
all-17 sweep is one point each; startup wall seven. Frozen candidate retained.

| Fixed G instructions | Prior native cold / warm | New default cold / warm |
| --- | ---: | ---: |
| CodeLoad pair | 5.297268 / 5.335143 | 0.236879 / 0.275460 |
| Page | 1.152930 / 0.342342 | 1.152615 / 0.342324 |
| print(0) | 0.101853 / 0.026392 | 0.101859 / 0.026406 |

Page: -0.027% / -0.005%; startup +0.006% / +0.053%. No material regression.
Startup wall: prior 19.211 / 5.802 ms cold/warm; default 19.129 / 5.459 ms,
including spawnrss/taskset/exec. Ordinary code generation and output unchanged.
CodeLoad saves 95.5% / 94.8% instructions versus the current native opt-out.

| Score | Prior native | New opt-out | New default | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad cold point | 356 | 357 | 3774 | 19054 |
| CodeLoad warm median | 391 | 364 | 4464 | 22587 |
| Gameboy warm median | 8799 | 8814 | 8705 | 8202 |
| EarleyBoyer warm median | 7322 | 7341 | 7377 | 3104 |
| zlib cold point | 2084 | 2254 | 2675 | 2251 |

All 17 scores complete. The point sweep is noisy even between native controls;
do not assign causal point gains/losses. Repeated Gameboy is -1.2% versus opt-out;
its initial -9.2% point narrowed. EarleyBoyer's -32% point did not reproduce.
The full table and ranges are in the study. No all-other-score flatness claim.

Standalone fixed CodeLoad least peak: native opt-out 97.81 -> default 58.96 MiB
cold, 96.59 -> 54.79 warm. Faults 18330 -> 6817 / 18155 -> 6125.
Page least peak: prior 64.16 / 71.29 MiB cold/warm; default 63.80 / 70.93.
Drained private: prior 61.656 / 68.684; default 62.234 / 69.086 MiB (sub-1-MiB
changes, no retained-memory regression established). Warm startup 16.45 ->
16.24 MiB, faults 1206 -> 1212. Adaptive peaks stay separate from fixed work.

## Earlier work and remaining costs

`d7e5f6fe` / `add5ab3d`: [unsigned-coercion study](zoo-tier0-uint32.md), frozen
pre-decision. `value >>> 0` uses one opcode versus three, 14 fewer bytes/site;
correct fallback, signed zero, source and suspension preserved. About 6% loop
instruction saving; controlled zlib 0.068% sync / 0.126% deterministic. Normal
background +2.05% observed with overlapping ranges, not an isolated opcode gain.
No extra root/cache/field. CLI +1,136 bytes; runtime Wasm +88; native spans flat.

zlib is finite; the old timeout was insufficient. Native-lazy eval cannot close
CodeLoad's compile gap. [Large-program tiered losses](zoo-tiered-losses.md) remain
report-only. CodeLoad still costs about 2.2x / 2.6x QuickJS fixed instructions;
Gameboy retains a small cost. Source staging/parsing, bytecode dispatch, absent
OSR, native fallback/promotion, surviving closures and compiler/runtime working
sets remain. No broader architectural switch is justified by these samples.

No push, merge/rebase, stash or protected-file edit. Scratch stays in this
worktree. Release uses the wrapper's existing `b` alias under host build slots,
4-GiB scope and CPU budget because `build --release` combines profiles. Agent
scripts and RUSTC_WRAPPER/CARGO_TARGET_DIR unchanged. agents.py/diff checks pass.
