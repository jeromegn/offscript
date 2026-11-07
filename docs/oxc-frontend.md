# Oxc frontend lane

Branch: `agent/oxc-frontend`; session starts at `47998e8a` after the required
`git merge test262/trunk` (already up to date).

## Deliverable

Migrate `FERROSCRIPT_PROBE_FUNCTIONS` from Boa to checked oxc syntax.
Boa deletion remains incomplete; the next step is compatibility parsing/lowering.
No unit format, runtime ABI, or lazy cache identity changed.

- Delete the Boa probe visitor/parser/interner consumer. Build the small probe
  directly in the oxc arena; no per-function parse or whole-body deep clone.
- Keep the original source and catalog coordinates, including method starts,
  Unicode scalar columns and concise-arrow spans. IDs remain postorder; computed-name traversal can change numeric IDs.
  Directives retain their position/strictness. Concise arrows become AST block
  bodies with an explicit return; their original source reflection stays exact.
- Rebuild semantic scopes/captures after injecting references. This is necessary
  when probes capture a local `print` or `globalThis` from an enclosing function.
  Release the original catalog before constructing its replacement.
- Probe runs compile eagerly, including CLI `--lazy` and `--tiered`; preserve
  the lazy artifact descriptor contract while selecting no deferred functions.
  Construct minimal eager options instead of copying an unused profile/eager set.
  Independent dynamic-script embedding requests remain outside this unit probe.
- The flag no longer disables ordinary oxc eager lowering. An internal empty
  page bootstrap cannot overwrite the user's probe table. Unsupported oxc unit
  syntax reports an error instead of entering a Boa instrumentation fallback.
- Remove the obsolete probe guard from Boa tier-0 shell preparation. Normal
  compilation performs no AST instrumentation or scope rebuild.

## Correctness

- New `tests/js/oxc-function-probes.js` covers nested captured bindings, repeated
  calls, strict directives, methods/accessors, generators, derived constructors,
  private fields/super, expression/nested/async arrows, async functions and exact
  function source reflection. It has an exact `.stdout` fixture.
- Focused unit test compiles that fixture with probes and executes it, checks
  application output, unique first-call IDs and original profile coordinates.
- CLI probe verification compares the table byte-for-byte with the pre-change
  release CLI and checks exact application output at eager/lazy/tiered settings,
  with `FERROSCRIPT_OXC_NATIVE_STATS=assert`.
- Additional CLI comparison checks astral Unicode, CRLF, U+2028 and U+2029.
- Real base.js probe-enabled eager compilation succeeds: all 15,451 source
  coordinate rows match Boa's set. Table IDs differ with visitor ordering;
  use the table emitted by the same run, as the profile tooling already does.
- Whole-module regression and filtered encode-checked tier-0 corpus at threshold
  2 pass at both compiler optimization settings. The filtered independent corpus
  passes at threshold infinity and checks that no native compilation occurs.
- Test262 `language/expressions/arrow-function`: 643/643 pass at each optimization
  setting. This is the merge-queue selection for this change.
- Library run: 401 passed, 18 ignored (before the final probe-specific test was
  added). The integrator should rerun full `--lib` on the committed head.

## Cost model and measurements

Measurement-only work was one Boa parse plus a deep clone of every visited
function body, potentially cloning nested functions repeatedly. The replacement
allocates a fixed-size probe AST per function, shifts each body's statement
handles once, and wraps concise expression arrows without copying their syntax.
One extra semantic/catalog pass is needed only for measurement runs. All arenas,
scopes and the table string die with that compile; the JS seen-array deliberately
lives for the measured realm. Vec growth can retain old arena capacity until
compile completion. No new process-global cache or unbounded native root exists.

Release `size -A`, same build commands, exact pre-change head versus this step:

| ELF text bytes | Before | After | Change |
| --- | ---: | ---: | ---: |
| CLI (`.text` + `.text.ferroscript_startup`) | 48,147,936 | 48,185,872 | +37,936 (+0.079%) |
| `tier0_prepare` (`.text`) | 37,408,112 | 37,396,272 | -11,840 (-0.032%) |

CPU 18 under the shared measurement lock; default flags, no function probes.
`vs-quickjs.py`, final 7 repetitions: print(0) preparation is 35.8 MiB / 2,163
minor faults versus QuickJS-NG 14.4 MiB / 232. Base is 80.9 / 35.0 MiB,
19,121 / 8,603 faults. TypeScript is 104.6 / 66.2 MiB. Page is 67.0 / 35.1 MiB.
Timing is noisy: final base F/Q wall is 168/157 ms and page 316/304 ms;
an earlier run was 154/148 ms and 170/155 ms. Host load exceeded 47. No
ordinary wall-time or RSS win is claimed.

`rss-measure.py`, final 7 interleaved repetitions against the supplied main:

| Preparation | Main / candidate peak KiB | Main / candidate faults |
| --- | ---: | ---: |
| print(0) | 31,676 / 36,288 | 2,197 / 2,129 |
| base.js | 76,648 / 81,416 | 19,177 / 19,151 |
| typescript.js | 102,232 / 105,828 | 26,445 / 26,435 |

`prepare-measure.py`, 3 repetitions, Bowser total instructions: base
845,713,106 / 845,730,646 (main/candidate); TypeScript
1,293,247,203 / 1,293,399,210. Ordinary preparation work is effectively unchanged.
Main comparisons include the earlier lane commits too.

Exact pre-step RSS comparison, repeated 21 times before cold annotations:
print(0) 32,440 / 34,836 KiB; base 78,480 / 80,832 KiB. The final 7-repeat
comparison still has higher RSS (print 31,792/37,188; base 78,244/80,592 KiB),
with fewer faults. Cold/out-of-line annotations did not resolve the difference.
Sampling `/proc/PID/smaps` puts much of the gap in cached runtime native-image
mappings: 4,784 / 7,452 KiB resident for byte-identical 9,509,032-byte `.cwasm`
files. Sampled anonymous RSS differs by 768 KiB; executable RSS by 756 KiB.
This supports a mapping/residency contribution, not a proven live-allocation
regression or a memory win. Preserve this caveat when evaluating the branch.

Probe-enabled runtime-linked compile, 1,000 outer + 1,000 inner functions,
identical profile tables, final 7 interleaved repetitions: CPU user+sys
323.4 / 278.3 ms (-13.9%), faults 18,401 / 17,319 (-5.9%), peak RSS
91,684 / 90,784 KiB. Earlier paired runs also reduced CPU/faults but had mixed
RSS results (including 89,452/89,996 KiB). Reduced work/faults did not establish
a reliable RSS reduction.

Logs, exact before/after binaries, perf JSON and probe comparison scripts stay
in `target/oxc-session32/`.

## Next step and risks

Remove Boa compatibility parsing from `src/script_frontend.rs`, then backend,
module/eval/lazy fallbacks and their visitors. Shared JAWSM `Interner`/`Sym` and
AST helpers still block deleting `vendor/boa-*` and their Cargo entries.
Do not delete those dependencies until the consumer inventory is empty.

Probe mode intentionally changes execution/output, forces eager compilation and
rejects unsupported oxc syntax. It is for first-call measurement, not tiered
performance measurement. No ordinary-path RSS win is claimed from this step;
most Boa code is still linked. Check the fixed-RSS increase during merge
measurements; cold-code placement is a hypothesis, not an established cause.
Broader gates remain the integrator's job.
