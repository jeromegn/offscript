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
