# Eager AST arena storage

Session base: `41c09d51` after merging `test262/trunk`. Ownership stays in the
parser outside preparse; no tier 0, catalog, semantic, allocator, or AST schema
changes. No serialized unit format or cache identity change.

Parser lists now stage their elements in `SmallVec` (four entries inline), then
move them into exact-size arena storage. This covers ordinary lists, argument
and property lists with more than one element, function/program statements, and
the existing parameter/declarator helper. Empty/singleton delimited fast paths
remain. Comments likewise stay movable until indexes and attachment flags are
final, then transfer once. Finalization does not clone boxed subtrees; ordering, spans, attachment flags,
and returned AST field types stay the same.

Scratch ownership ends at list finalization or parser destruction. Large lists
have input-sized temporary capacity and briefly overlap their final arena copy;
there is no pool or cache retaining them. The process measurements below include
this temporary memory and any allocator retention.

## Arena attribution

Decimal MB; diagnostic builds, separate from performance runs. The visitor unions
node address ranges (so inline nodes are not counted twice), includes live list
payloads and decoded text, and counts list spare capacity separately. Program's
stack header is excluded from eager reachable bytes. Residual includes abandoned
buffers/nodes, alignment, and allocations not exposed by the ordinary AST walk;
it is not an exact counter of abandoned vector buffers.

| Eager production parse | Base.js | TypeScript.js |
| --- | ---: | ---: |
| Arena used, baseline | 21.379 | 20.779 |
| Arena used, candidate | 19.632 | 18.449 |
| Reachable AST payload | 18.928 | 18.074 |
| Candidate vector spare | 0.058 | 0.029 |
| Reserved arena capacity, both | 33.537 | 33.537 |

Used arena bytes fall 8.17% / 11.21%. The corresponding full-parse totals fall
43.491 -> 40.675 MB / 52.337 -> 46.053 MB; reachable payload remains unchanged
(39.640 / 45.459 MB, including the stack header).

The largest eager base declarator list has 4,109 elements of 56 bytes but
previously retained capacity 8,192 plus old growth buffers. TypeScript's eager
comments have 9,748 elements of 24 bytes, previously capacity 16,384; full parsing
has 34,238 comments, previously capacity 65,536. These explain why large-list
finalization matters beyond staging only sixteen entries.

Decoded text observed by the visitor is only 14,650 / 1,138 bytes, including
339 / 189 duplicate bytes. Most identifier/text data borrows source. Node layouts
are already packed; major structures include 64-byte static-member nodes and
32-byte identifiers. Changing their representation would need broader API and
generated-code work. Reserved chunk slack is not evidence of resident pages,
so chunk growth is unchanged.

## Validation and measurements

Release builds via `scripts/agent-cargo.sh rustc --release`; CPU 19 under the
host measurement flock, compiler/Rayon threads = 1. Frozen main and the local
baseline are `41c09d51`. `rss-measure.py`: seven interleaved processes, least
peak RSS / median faults. `prepare-measure.py`: five interleaved phase windows,
source-cold, Bowser configuration. Work/cache paths must be absolute: relative
RSS-harness work paths disable Ferroscript's cache and invalidate the comparison.

| Frozen main -> candidate | Base.js | TypeScript.js |
| --- | ---: | ---: |
| Peak RSS, MiB | 74.63 -> 73.32 | 99.20 -> 98.37 |
| Process minor faults | 19,076 -> 18,539 | 26,284 -> 25,979 |
| Preparation instructions, G | 0.85317 -> 0.85682 | 1.29705 -> 1.30361 |
| Preparation wall, s | 0.16166 -> 0.16099 | 0.23734 -> 0.23631 |

Faults fall 2.82% / 1.16%. Instructions rise 0.43% / 0.51%; wall is effectively
flat. A separately built same-source baseline gives faults -2.76% / -1.14%,
nominal RSS -1.32 / -1.21 MiB, and instructions +0.43% / +0.51%. RSS differences
are below the stated host noise threshold; no reliable RSS win is claimed.
Small-script faults are unchanged (2,123 -> 2,124). Wasm output byte counts stay
1,474,466 / 1,936,529. Temporary scratch and global-allocator retained pages
explain why the arena saving must not be equated with an RSS reduction.

Native CLI file size falls 88,713,424 -> 88,604,992 bytes; ELF `size` reports
text/readonly data 71,684,999 -> 71,635,287 (-0.07%), writable data
1,297,064 -> 1,295,184 and BSS 19,968,356 -> 19,970,748 bytes. These are file/
layout measurements, separate from RSS. AST node and returned vector layouts
are unchanged.

The generic iterator transfer originally added more instructions. Finalization
now uses one bulk ownership move into preallocated arena space and clears the
scratch length before freeing its buffer; no per-element capacity checks remain.

Seven-run `vs-quickjs.py` candidate/QuickJS results: base preparation wall
0.177 / 0.166 s, RSS 74.7 / 34.9 MiB, faults 18,528 / 8,604; TypeScript
0.274 / 0.245 s, 99.4 / 66.2 MiB, 25,942 / 16,637 faults. Page wall is
0.210 / 0.179 s, RSS 66.6 / 35.3 MiB, faults 16,434 / 8,653. Wall varies
materially between runs on this host. The overall QuickJS memory and wall-time
target remains unmet.

Seven source-cold, shared-engine page runs per binary (`e2e.py --policies tiered`,
separate baseline/candidate invocations): median instructions 1.16587 ->
1.16753 G (+0.14%), wall 0.2321 -> 0.2231 s, minimum RSS 65.22 -> 66.47 MiB.
Both produce the expected page result. The sequential groups and noisy RSS/wall
samples support no claim of a page-speed or resident-memory win.

Checks on the final production build:
- `--lib`: 403 passed, 18 ignored, no failures.
- `arena-lists` and existing `tier0-preparse-header-lists`: both whole-module
  variants pass (four runs).
- Filtered `arena-lists, tier0-preparse-header-lists, tier0-preparse-array-heads`:
  tier 0 threshold 2 with encode checking, independent threshold infinity pass.
- Test262 `language/expressions/object` and `language/expressions/call`:
  2,419 / 2,423 pass in **each** configuration. All four failures are the existing
  `call/tco-non-eval-*.js` RangeErrors; frozen main reproduces identical path,
  mode, status, error type and message in both settings. No new failing variant.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Scratch receipts, attribution probe source and temporary instrumentation recipe
are under `target/oxc-arena/`; no diagnostic instrumentation is delivered.
Remaining cost is chiefly 18–19 MB of live eager AST. Reducing its lifetime in the mem-prep lane should matter more than further
packing the remaining padding. Remaining list builders (e.g. classes/bindings)
can be revisited if their small residual storage becomes material.
