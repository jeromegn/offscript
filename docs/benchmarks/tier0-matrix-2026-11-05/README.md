# Tier 0 full-matrix passing sets, 2026-11-05

Tested compiler source: `df7abc8aa55b3384300956fdae6a6dcf0622b202`.
Every full run selects 47,792 core/Annex B files, comprising 91,698 variants.
The final consolidated receipt is `../tier0-matrix-2026-11-05.json`.

Each `*-passing.json.gz` expands to a sorted JSON array of
`[test path, strictness mode, engine]` triples. Metadata records the uncompressed
passing-set hash, compressed archive hash, selection hash, report hash and
results hash. The original reports and logs remain under this worktree's
`target/`. Each `*-nonpassing.json` preserves every non-passing variant and its
structured outcome, including messages and diagnostics.

The off, zero, infinity and threshold-2 shipping runs each pass 91,595 variants and have
identical passing sets (SHA-256
`eefe16eeeb7729a38c0542a79b5f6b1908a2d995e7d6eebda897fdacd3f7cced`).
Their 103 shared non-passing variants are baseline failures, not tiering losses.

Full shipping reproductions, from this worktree:

```sh
env -u FERROSCRIPT_TIER_THRESHOLD FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-test262.sh
FERROSCRIPT_TIER_THRESHOLD=0 FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-test262.sh
FERROSCRIPT_TIER_THRESHOLD=inf FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-test262.sh
FERROSCRIPT_TIER_THRESHOLD=2 FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-test262.sh
```

To reproduce one listed failure, append `--path PATH --batch-size 1` to the
corresponding command. Unicode comment exhaustive-eval cases remain subject to
the wrapper's 90-second timeout; batch size can affect the time spent before
that limit. Use the full run's default 32-case batches to reproduce the matrix
configuration exactly.

The full threshold-2 unoptimized selection passes **91,578/91,698**: 17 fewer
than shipping off, with no gains. All 17 also fail with tiering off unoptimized,
with identical status, phase, error type, message and stdout. They comprise 13
borrowed Array-method tests using `arguments`, and four string-content assertions
(two variants each of legacy `anchor()` and JSON ASCII escaping). The exact
variants and outcomes are in `2-unoptimized-nonpassing.json` and
`unoptimized-off-delta-proof.json`; these are compiler-configuration differences.

Reproduce the unoptimized matrix, or its additional failures in either mode:

```sh
env -u FERROSCRIPT_AGENT_TEST_OPTIMIZED FERROSCRIPT_TIER_THRESHOLD=2 scripts/agent-test262.sh
env -u FERROSCRIPT_AGENT_TEST_OPTIMIZED FERROSCRIPT_TIER_THRESHOLD=2 scripts/agent-test262.sh --paths-from docs/benchmarks/tier0-matrix-2026-11-05/2-unoptimized-loss-paths.txt
env -u FERROSCRIPT_TIER_THRESHOLD -u FERROSCRIPT_AGENT_TEST_OPTIMIZED scripts/agent-test262.sh --paths-from docs/benchmarks/tier0-matrix-2026-11-05/2-unoptimized-loss-paths.txt
```

Reproduce all 103 shared shipping baseline failures (57 files):

```sh
env -u FERROSCRIPT_TIER_THRESHOLD FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-test262.sh --paths-from docs/benchmarks/tier0-matrix-2026-11-05/baseline-nonpassing-paths.txt
```

The final shipping threshold-2 repeat executes all 91,698 variants with **zero
result reuse** and again passes 91,595 with the same passing-set hash. Its
`2-optimized-final-*` artifacts preserve that independent repeat. No source fixes
were necessary; the 17 unoptimized configuration differences remain unchanged.
