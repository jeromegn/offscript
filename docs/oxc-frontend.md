# Oxc frontend lane

Branch `agent/oxc-frontend`; merged `test262/trunk` first (`ef6b7904`).
Scratch and measurement receipts: `target/oxc-session54/`. Nothing pushed.

## Deliverable

Derived constructors in tiered eval reuse the checked Oxc owner when the class
has no fields, static blocks or private names. All four class-island forms use
the existing derived-constructor bytecode, promotion kind and class reflection
endpoints. The catalog distinguishes `super()` from super-property access;
constructor-call arguments still get the ordinary lexical/scope traversal.

The setup-recipe recognizer accepts Oxc's private class-name Scope wrapper.
It retains the checked Scope restoration and saved-local clearing on normal
completion. On throw the borrowed frame is discarded; the exact guarded
catch/rethrow envelope has no other observable action. Unknown wrappers,
unsupported operations and abrupt exits retain native helpers. This uses the
existing recipe vocabulary and unit ABI, so no cache identity bump is needed.

This is a bounded migration step, not complete Boa removal. Super-property
access, arrows calling super, contextual new.target arrows, direct eval/with
inside deferred callables, initializer hooks and private names retain fallback.
The inherited pre-super eval-arrow limitation is unchanged.

## Cost model

Work is once per dynamically compiled eval source, not per constructor call.
Accepted evals avoid the compatibility AST/interner/scope graph and its source
shells/reparses. The catalog records super-call context without a spurious property-access visit.
The recipe change adds constant-size structural checks with no new cache,
source copy, endpoint scan, runtime root or retained pool.

Measurement caught a serious intermediate regression: Oxc's unrecognized
Scope wrapper left a native class helper, causing one Wasmtime compilation
per eval even at infinity. Thirty cold factories took 1,427M instructions
versus supplied main's 599M. The guarded recipe extension removes that
avoidable native work. Inner data programs still reject unsupported control
flow, and cleanup remains represented rather than dropped.

Native helper IR/Wasm for unsupported shapes and original reflected source
remain costs. No broad runtime memory win is claimed.

## Correctness

`tests/js/oxc-tiered-eval-derived-constructors.js` covers declarations,
expressions, anonymous initializers and assignment classes; captures, defaults,
arguments, new.target, Reflect.construct, spread super arguments, replacement
receivers, nested derived classes, pre-super/double-super errors, derived return
rules, invalid heritage/prototypes, direct eval captures and Unicode reflection.
It is guarded for ordinary whole-module execution.

Final checks:
- Library suite: 457 passed, 22 ignored, zero failures.
- Whole-module regression: default and unoptimized both pass.
- Linked assertion corpus at threshold 2 with text encoding checked: 8 cases,
  217 interpreter entries, 110 compilations, zero failures; logged promotions
  all use Oxc.
- Independent corpus at infinity: 8 cases, zero regressions or unexpected
  native promotion below threshold.
- Shipping CLI regression at infinity and threshold 2 passes. Seven eval roots
  log data-only setup at infinity after the recipe fix.
- Test262 direct eval + class subclass: 552/552 variants at both settings.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Receipts include `lib.log`, `js-final.log`, `corpus-{linked,independent}.log`,
`recipes-final-inf.log`, `recipes-release-test.log`, and
`test262-recipes-{unoptimized,optimized}.log`.
No checkpoint gates, full corpora, full Test262 or protected-file edits.

Lane-check Test262: `language/eval-code/direct`,
`language/statements/class/subclass`.

## Preparation regression audit

Exact release builds use `scripts/agent-cargo.sh rustc --release --example
tier0_prepare` and `scripts/agent-cargo.sh rustc --release --bin ferroscript`.
The prior handoff identified a test262/release profile mismatch behind the
historical preparation excess. Before this session's deletion step, five
matched-release paired measurements against the supplied-main probe show
Bowser base 866.599M -> 864.394M instructions (-0.254%) and TypeScript
1,314.695M -> 1,271.131M (-3.314%). There is no remaining preparation excess
to recover in this checkout. These reductions include other trunk changes;
they are not credited to this migration. Historical d2ea9b4b was not isolated.


## Final measurements

CPU 14 under the shared lock, after this lane's tests finished. Probes/CLI are
exact release builds; supplied-main binaries were copied before work, with
SHA-256 receipts in `main-sha256.txt`. These are full branch-versus-supplied-main
comparisons, including unrelated trunk changes.

Five paired preparation samples, millions of user instructions:

| Bowser source | Supplied main | Final | Change |
| --- | ---: | ---: | ---: |
| base.js | 866.605 | 866.629 | +0.003% |
| TypeScript | 1,314.585 | 1,273.198 | -3.148% |

Base preparation remains level; TypeScript's reduction was already present
before this migration and is not its claimed win. CLI preparation is similar.

Five alternating cold-cache runs of 30 distinct derived-eval factories at
infinity: **598.842M -> 588.289M instructions (-1.76%)**. Least peak RSS
43,048 -> 37,560 KiB (42.0 -> 36.7 MiB); process minor faults 2,894 -> 2,933.
Median total CPU 68.001 -> 72.865 ms and cycles +5.07%.
A second quiet five-pair pass confirms 598.825M -> 587.887M instructions
(-1.83%), RSS 43,064 -> 37,552 KiB, and faults 2,895 -> 2,942. Its median
CPU is 63.187 -> 62.755 ms and cycles -2.10%. Timing varies; no CPU speedup
is claimed. The repeated 5.4 MiB RSS reduction exceeds the host noise threshold.
These are source-preparation/cold-call costs, not constructor-call throughput.

Seven-run vs-QuickJS final Bowser print(0): **31.9 MiB / 1,567 faults** versus
QuickJS-NG **3.5 MiB / 260 faults**. Page 0.173 versus 0.179 s; 63.2 versus
35.1 MiB. Paired whole-process preparation (main -> final), KiB / minor faults:
print(0) 30,328/1,613 -> 31,932/1,570; base 59,356/10,133 -> 59,092/10,079;
TypeScript 83,692/17,692 -> 82,188/17,590. None of those RSS deltas exceeds
the host's 3 MiB noise threshold. The small-script floor remains unresolved.

ELF `.text*` bytes, supplied main -> final: probe 36,997,808 -> 37,003,568;
CLI 47,639,328 -> 47,649,456. There is no large deletion in this step.

Receipts: `prep-quiet/results.json`, `eval-quiet/results.json`,
`eval-quiet-repeat/results.json`, `vsq-quiet/`, `rss-quiet.json`, `size-*-final.txt` and `final-sha256.txt`.

## Next

Migrate initializer hooks and inherited private/super/lexical-this contexts,
then remove the eval shell and Boa scope adapter. Shared JAWSM AST migration
and vendor/Cargo deletion follow. Modules, deferred native bodies and the
shared interner already have Oxc/engine owners; Boa remains linked through
compatibility lowering and the shared JAWSM AST.
