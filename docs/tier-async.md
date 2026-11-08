# Asynchronous tier-up lane

Session base `2986d686` merges trunk `937395bf`; main probe is `aca8f7c0`.
This session restores preparation-memory reclamation for managed tier-up.
`--tiered` remains opt-in; default execution policy is unchanged.

## Change and cost model

The CLI already deferred a process-wide allocator release until its first native
compiler view. That callback stayed on the preparation thread's Runtime, while
managed tier-up initialized a different Runtime on a Rayon worker. The async
path therefore retained the preparation reserve alongside the native compiler.

- Carry that existing callback to the first managed job, once per Store.
  Request it before building the worker view, releasing unused capacity after
  the view initializes and before lowering the hot batch. Eligibility remains
  large (at least 1 MiB), freshly prepared scripts with a host-supplied callback.
- The additional state is one optional function pointer. No new source/module
  copy, entry allocation, Wasm try region, host crossing, queue or GC root.
  Cold tiny scripts start no pool and never invoke this deferred callback.
- Keep the existing bounded lazy pool (default compiler budget capped at two),
  full optimization, native-only synchronous fallback and safe-point installer.
  Deterministic mode still uses one worker and waits at the next safe point.
- Add opt-in worker/frontend/native/drained load-memory marks. The reclaimer API
  docs now specify that the second callback can run on a background compiler
  thread and should release process-wide capacity when preparation ran elsewhere.
- Unit format is unchanged; lazy identity remains
  `tier0-async-agent-body-publication-v120`.

A worker-view snapshot drops anonymous RSS from 33.6 to 25.2 MiB at reclamation.
The identifiable worker stack mappings reserve 16 MiB each but contain only
652 KiB resident with one worker, 668 KiB combined with two in the page snapshot.
Shrinking their reservation would not address the dominant measured cost and
would reduce the existing compiler recursion margin. Program pins share Arcs;
canonical-name snapshots/caches and compiler views remain live and bounded.
Coalesced modules still require native code and at least one 64-KiB guest page.

## Measurements

Guest CPU 15 under both host measurement locks. Zoo uses two workers pinned to
12 and 13 (two additional cores); the page uses one worker pinned to 12.
Frontend/global Rayon budgets are one. Cold script units, seeded runtime and
optional-engine caches. All times include preparation; CPU includes all threads.

Main is the supplied release executable; lane binaries use the mandated Test262
profile (JAWSM unoptimized). Do not attribute the entire main/lane difference to
async tier-up. The matched memory control disables only the worker reclaimer,
retaining the new diagnostic marks so both private-memory snapshots follow
`finish_tier_up`. Production source was restored; rebuilt CLI is byte-identical
to the measured after binary. Timing/RSS runs exclude diagnostics; private
snapshots are separate diagnostics at that drained turn boundary.

Seven interleaved runs: medians for times/faults, least peak RSS.

| Metric | Main | Reclaimer off | Reclaimer on |
| --- | ---: | ---: | ---: |
| Page wall ms | 170.86 | 201.10 | 200.11 |
| Page total CPU ms | 168.58 | 208.75 | 209.56 |
| Page peak RSS KiB | 64892 | 79988 | 71660 |
| Page minor faults | 11396 | 11207 | 11760 |
| Page private dirty KiB | 38060 | 47256 | 39984 |
| Page private clean KiB | 1536 | 31440 | 30484 |
| Page total private KiB | 39596 | 78696 | 70468 |
| Tiered print(0) wall ms | 8.14 | 9.94 | 10.06 |
| Tiered print(0) CPU ms | 6.99 | 8.90 | 8.72 |
| Tiered print(0) RSS KiB | 16648 | 24168 | 23964 |
| Tiered print(0) faults | 1205 | 1470 | 1477 |
| Tiered print(0) private dirty KiB | 7472 | 8448 | 8444 |

Residual page peak RSS against main: **+6768 KiB
(+10.4%)**; private dirty: **+1924 KiB**.
Total private also includes reclaimable file-backed private-clean pages, whose
ownership varies with concurrent mappers and binary/profile differences.
The independent `page-rss.py` check (five interleaved runs) reports
65000 KiB main / 72848 KiB after.
No small-script RSS win is claimed below the host's 3-MiB noise floor.
Default print(0) before/after: 29.49/28.23 ms,
3311/3310 faults.

Original Zoo harness, three cold processes, 1800-second timeout. Before is the
trunk-synced lane before this fix; after keeps the existing asynchronous gains.

| Score | Main | Before fix | After fix |
| --- | ---: | ---: | ---: |
| Box2D | 1829 | 3596 | 4089 |
| Gameboy | 3759 | 5093 | 5302 |
| Mandreel | 716 | 783 | 764 |
| MandreelLatency | 2266 | 2642 | 2631 |
| PdfJS | 3370 | 3990 | 5057 |
| NavierStokes | 3136 | 2999 | 3229 |
| Richards | 1629 | 1626 | 1543 |
| Splay | 3798 | 3920 | 4987 |
| SplayLatency | 3080 | 2702 | 3190 |
| zlib | 1481 | 1323 | 1415 |

A five-pair interleaved Richards repeat gives 1765 before /
1770 after (+0.3%).
Cold wall scores vary with host load; no page CPU/wall-time win is claimed.
Raw evidence and control recipe: `target/tier-async/memory-session/`.

## Validation and handoff

- Six focused background unit tests pass. The extended managed-worker test
  checks deferred release once on a worker, no cold release, in both modes.
- Filtered independent tier-0 corpus: background, eval-background and mid-turn,
  threshold two, deterministic and real async; both compiler configurations pass.
- Ordinary mid-turn JS regression passes in default and unoptimized modes.
- Function.prototype.call and generator-expression Test262: 636/636 pass in real
  async unoptimized, real async optimized, and deterministic optimized modes.
  Latest optimized real report: `20261108T190446.694406575Z`.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Integrator Test262 directories remain `language/` and `built-ins/Function`,
including eval-code, classes and generators. Prior broad real-async validation
was 44430/44483, with all 53 nonpasses reproduced on main. This session runs only
focused checks; checkpoint gates are left to the integrator.

Apply the user's one-off exception to residual page peak RSS only. No gate was
changed. Remaining costs include live compiler/name metadata, optimized code,
per-module guest pages and initial compiler work; active frames still need OSR
for acceleration. Next step: normal integration gates and landing this session.
