# Oxc frontend lane

Branch: `agent/oxc-frontend`.

## Session deliverable

Batch 166 rejected `da8eff53` for a merge conflict, before running gates.
Merged `test262/trunk` in `98c8d21f`; resolved the single cache-identity conflict
with a fresh combined identity. Earlier module and deferred-body removals remain
on this branch.

Remove eager dynamic-unit retries through Boa:

- Eager scripts, indirect/direct eval and function constructors use checked oxc
  lowering. Delete `parse_source`, the unprepared `Unit::Script` variant, and
  the duplicate eager script preparation branch.
- Unsupported caller-private access and super-call contexts remain explicit
  lowering errors. Validate contextual syntax before reporting Unsupported.
  Strings containing `#`/`super` and eval-local private classes remain valid.
- Carry caller-private validation names through nested eval at the shared unit
  boundary, including the retained tiered path. Seed names only when nested
  direct eval can use them; ordinary eval does not materialize the grant.
- Add native Annex B call targets for assignment, update and for-in/of heads.
  Reuse the existing runtime ReferenceError helper; evaluate the call once,
  throw before the RHS, and preserve the loop's iterator-close handling.
  Logical call assignments remain syntax errors.
- Keep ordinary lazy eval/with bodies eager, matching the compatibility guard.
  Keep tiered retry preparation on the bytecode catalog path, without summaries
  on retry; do not turn a tiered retry into ordinary native lazy selection.
- Refresh both lazy cache identities with a separate frontend revision. Keep
  trunk's shared policy tags, avoiding another conflict on the batch-166 line.
  No serialized layout change.
- Add `tests/js/oxc-eager-dynamic-boundary.js` with dynamic feature detection.

## Cost model

The common eager path already used oxc. This removes its compatibility retry,
not the linked Boa parser or AST code. No general preparation-memory win is
expected. A rejected contextual eval avoids the former native catalog and Boa
parse/scope construction. A failed private-free parse is revalidated with the
caller grant only on the cold private-token path; do not confuse this temporary
second parse with a retained representation.

Nested eval interns the caller names directly from the existing request. Its
frame and parser/catalog metadata die with this compilation; no cache or root
is added. The empty iterator allocates no vector. Eval/with selection does not hash source
when no native lazy batch can be created. Call-target lowering adds no
normal-operation wrapper or try region, and reuses the runtime's error helper.
Source wrappers and tiered preparation's Boa AST/scope mirror remain costs.

## Correctness and measurements

- Whole-module regressions: four cases pass across both optimizer settings.
- `--lib`: 406 passed, 18 ignored. The focused cache replay/identity test also
  passes after the final cache revision and source-hash change.
- Fresh-cache, encode-checked selection: 10 variants each at thresholds 0 and
  2; threshold 2 records 135 interpreter entries and 25 native compilations.
- Independent selection at infinity: 10 variants, zero regressions, zero heat
  promotions, first-use native contexts or first-call native bodies.
- Filter: `oxc-eager-dynamic-boundary,oxc-early-errors,tier0-eval-expressions,`
  `tier0-eval-functions,tier0-eval-closures,tier0-eval-completion,`
  `tier0-function-constructor`.
- Test262 at both optimizer settings: Function/eval 909/913, Annex B call
  targets 7/7. Frozen supplied main has identical results; zero main-pass
  losses. The four failures are unchanged cross-realm error constructors.
- `scripts/agents.py check --path .` and `git diff --check` pass.

CPU 18 under the shared measurement lock; frozen supplied main versus final
release CLI/probe, seven interleaved RSS runs and three instruction runs:

| Bowser preparation | Peak KiB, main / candidate | Faults, main / candidate |
| --- | ---: | ---: |
| print(0) | 32,272 / 34,260 | 2,193 / 2,178 |
| base.js | 73,720 / 73,800 | 19,159 / 18,163 |
| TypeScript | 99,260 / 99,128 | 26,351 / 25,237 |

RSS is essentially unchanged; small-process variation below 3 MiB is noise.
Bowser instructions: base 853,238,328 / 875,429,963 (+2.60%); TypeScript
1,297,158,163 / 1,326,919,428 (+2.29%). These are whole-branch comparisons,
including earlier unlanded removals and merged trunk changes. The changed eager
fallback is not entered by positive-threshold direct script preparation. Do not
attribute either the reduced faults or increased instructions to this step.

`size -A` release CLI: `.text` 44,464,608 bytes and startup text 3,273,408;
combined 47,738,016, versus supplied main's 48,156,000 (417,984 fewer bytes).
This is a whole-branch executable-size comparison, not resident-memory evidence.

Final reverse-order `vs-quickjs.py` repeat, seven runs, candidate / QuickJS:

| Workload | Wall s | Peak MiB | Faults |
| --- | ---: | ---: | ---: |
| print(0) preparation | .014 / .002 | 33.8 / 15.7 | 2,124 / 232 |
| base preparation | .166 / .159 | 72.9 / 35.0 | 17,994 / 8,603 |
| TypeScript preparation | .257 / .241 | 97.0 / 66.2 | 25,132 / 16,638 |
| Page | .196 / .179 | 64.8 / 35.1 | 16,621 / 8,654 |

Timing is noisy: candidate/QuickJS page medians were .268/.247 s in the first
pair and .196/.179 s in the reversed repeat. No wall-time win is claimed.
QuickJS's memory/fault advantage remains. Print(0) peak RSS differences between
binaries vary with order; do not infer a small-script memory change.

The broader development filter found an existing threshold-zero failure in
`tier0-eval-function-environments.js`: top-level arrow eval accepts `new.target`
instead of reporting SyntaxError. The saved pre-session CLI reproduces it.
The final focused selection excludes this unrelated case; no gate was changed.

Test262 selections for the integrator:

- `built-ins/eval`
- `built-ins/Function`
- `annexB/language/expressions/assignmenttargettype`
- Keep earlier selections `language/statements/class`,
  `language/expressions/tagged-template`, `language/module-code`, and
  `language/expressions/dynamic-import` for the earlier commits on this branch.

## Remaining Boa deletion

1. Tiered contextual eval and dynamic-function preparation still parse a Boa
   shell in `src/units.rs` / `src/script_frontend.rs`. Their selection and native
   creation/island outlining still use `src/lazy.rs` and JAWSM's compatibility
   AST. Port that outlining to oxc while retaining bytecode below the threshold,
   lexical/class grants, helper scope selection and iterator semantics.
2. Remove the engine's Boa scope adapter and migrate shared JAWSM AST/interner
   types. Ordinary eager syntax, modules and deferred promotion already use oxc.
3. Remove `vendor/boa-*` and Cargo dependencies, then measure matched ELF text
   and process faults. Boa has **not** been deleted by this session.

All scratch, frozen binaries, logs and measurement JSON are under
`target/oxc-session36/`. No checkpoint gate or full corpus was run; nothing pushed.
