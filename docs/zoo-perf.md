# Zoo performance lane

The user approved the dynamic-only default at 06:53 EST on 2026-11-09 through
the integrator note and updated standing brief. This supersedes the earlier
opt-in restriction. Source base for this follow-up is `add5ab3d`.

## Dynamic-code default

Supported direct/indirect eval and all Function constructor kinds start in tier
0. Ordinary scripts keep eager compilation. Opt out with
`FERROSCRIPT_EVAL_TIER0=0` or `run --no-eval-tier0`; an explicit `--eval-tier0`
overrides the environment. Embedders can select future Stores with
`set_eval_tier0_enabled(false)`; existing `set_eval_tier0()` remains compatible.
Global script tiering retains its existing policy.

The process choice uses the same one-byte atomic and cached environment state.
It is read once at Store initialization; worker setup/drain uses that Store's
policy. No Store field, source copy, cache or root is added. Unit format v19.
CLI runs use managed workers. Default embedding hosts can still configure their
own queues/workers after enable_dynamic, with synchronous promotion as fallback;
`FERROSCRIPT_TIER_ASYNC=1` selects automatic embedding workers. Explicit enables
retain their previous automatic-worker behavior. Pools still start only on hot
requests and retain their existing bounds and teardown.

The initial default patch auto-enabled embedding workers and broke existing
explicit worker setup and synchronous promotion tests. That is corrected. A
native import-cache regression now explicitly selects its native path; the data
expression regression covers the new default even under ordinary-script eager
policy. The full library suite passes **474**, 22 ignored, zero failures.

Release CLI checks pass default interpretation, environment opt-out, explicit
CLI opt-out overriding environment=1, explicit enable overriding environment=0,
and last CLI switch wins, using actual interpreter-body trace evidence and result
checks. Encode-checked threshold-2 and independently linked infinity selections
pass eight cases each. No Test262 was run.

[Default policy and validation](zoo-eval-default.md). A fresh release full-17
score sweep, page/startup/JSON and CodeLoad fixed-work controls are running in
`target/zoo-eval-default/`. This implementation checkpoint precedes the final
measurement handoff. Prior studies remain separately labelled.

## Completed pre-decision coercion work

Commits `d7e5f6fe` / `add5ab3d` and
[unsigned-coercion study](zoo-tier0-uint32.md),
[machine receipt](benchmarks/zoo-tier0-uint32.json), raw `target/zoo-eval-followup/`.
`value >>> 0` uses one opcode instead of three dispatches, saving 14 bytes per
site. Correct general fallback, IEEE-zero behavior, source and suspension are
preserved. No new root/cache/field. CLI +1,136 bytes; runtime Wasm +88 bytes;
serialized runtime and page-aligned text spans unchanged.

Three-run release counts: fractional/integer unsigned loops save about 6%.
Controlled zlib saves 0.068% synchronous / 0.126% deterministic. Normal-background
zlib median is +2.05%, overlapping ranges and publication-dependent work; no
isolated causal gain/regression or general throughput win is claimed. Six
ordinary Zoo instruction controls stay within 0.008%, all twelve setup/run
Wasm artifacts byte-identical. New default measurements are separate.

The frozen pre-decision CodeLoad flag scored 3323 cold / 4063 warm, versus eager
317 / 329 and QuickJS 17996 / 20296. Fixed flag work was 2.22x / 2.58x QuickJS,
about 95% below eager. No opcode-specific CodeLoad gain. Gameboy's flag penalty
was about 2.4%; source staging, parsing, dispatch, absent OSR, native promotion,
retained source/closures and compiler/runtime working sets remain costs.

Earlier standing work remains complete: zlib is finite (the old timeout was
insufficient), native-lazy compilation cannot close CodeLoad's gap, and the
[large-program tiering analysis](zoo-tiered-losses.md) remains report-only.
No push, merge/rebase, stash, protected-file edit or Test262 run. All scratch is
inside the worktree. Release builds use the wrapper's existing `b` alias under
the shared build-slot lock, 4-GiB scope and CPU budget because `build --release`
combines incompatible profiles. No agent script or wrapper/target setting changed.
