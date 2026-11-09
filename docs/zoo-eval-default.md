# Dynamic-code tier 0 default

The user approved this dynamic-only default on 2026-11-09 at 06:53 EST,
communicated by the integrator note and the updated standing brief. This
supersedes the earlier instruction to keep the experiment opt-in. Ordinary
scripts retain their eager compilation policy.

Supported direct/indirect eval and Function, AsyncFunction, GeneratorFunction
and AsyncGeneratorFunction bodies start in tier 0. The CLI uses existing managed
workers when hot. Embedding hosts can configure their own queue/workers after
`enable_dynamic`, or use `FERROSCRIPT_TIER_ASYNC=1` for automatic workers. The
existing synchronous promotion is retained when a host has no workers. Unsupported shapes and unindexed configurations retain their
native fallback. Thresholds, source reflection, scope/arguments, strictness,
cache bounds and worker lifetimes retain the existing protocol.

Opt out with `FERROSCRIPT_EVAL_TIER0=0` or `run --no-eval-tier0`. An explicit
`--eval-tier0` selects interpreter-first code even with the environment opt-out.
Embedders get the same default and can call `set_eval_tier0_enabled(false)` for
future Stores. Existing Stores keep their policy. `set_eval_tier0()` remains an
explicit enable for compatibility. `FERROSCRIPT_EVAL_TIER_THRESHOLD=0` continues
to select eager dynamic code; global script tiering still keeps its own policy.

The process override uses the same one-byte atomic storage, adding an explicit
off state. Environment/default selection is cached once per process. No per-eval
conversion, cache, payload copy, Store field or new root is added. An explicit
Store policy can replace its eval-only threshold; an already tiered ordinary
script keeps its global policy. The unit format remains v19.

The prior [unsigned-coercion study](zoo-tier0-uint32.md) is a frozen pre-decision
cohort. Default-selection validation is recorded separately here.
