# Oxc frontend lane

Branch `agent/oxc-frontend`; merged `test262/trunk` (`3a222536`) first.
Nothing pushed. Scratch, binaries and receipts: `target/oxc-session50/`.

## Deliverable

Remove the unused contextual pattern-helper path from the bytecode/frontend
metadata. Destructuring already emits interpreter operations: there are no
producers for `Body.patterns` or `Tier0Creator.declaration`. Delete their empty
vectors, relocation/lookup machinery, Boa pattern enum and declaration ordinal
counter, plus all always-true admission checks. Preserve the diagnostic JSON
`declaration: null` field. Class variable islands and their runtime ABI remain
active and unchanged.

Remove the old `has_direct_eval` fallback witness and its class-depth tracking.
It was always initialized false; current eval context travels in operands.
This does not broaden eval admission or remove the remaining class/eval shell.

Ownership bookkeeping now copies only the name used as its map key, reserves
known lexical-environment counts, and partitions closure/island lookups in one
pass. Islands no longer allocate duplicate unused closure entries. Maps and
vectors remain compile-local; there is no new cache or retained runtime root.
Binding layouts still share immutable Arcs. Emitted helpers, bytecode, source
records and the existing general fallback retain their ordinary costs.
Frontend cache identity: `tier0-oxc-no-pattern-compat-v12`.

## Preparation regression investigation

The supplied main probe still points to `52039e5e`. Shipping-equivalent control
built from merged trunk: five locked CPU-14 pairs measured +0.195% base and
+1.330% TypeScript instructions against it. The reported d2ea9b4b +2.6%/+2.3%
increase does not reproduce. Its eager-unit/eval changes are bypassed by the
classic-script direct preparation return; no new retry or source-copy pass
from that change runs in these probes. Current trunk also contains other lane
changes, so control-versus-final is the attributable comparison.

The required agent wrapper fixes the profile name to `test262`; Cargo rejects
both `--release` and a second `--profile`. Shipping-equivalent measurements use
`profile.test262.inherits="release"`, opt-level 3 (including `*` and jawsm), and
ThinLTO via Cargo `--config`, through agent-cargo. Control and final use exactly
those settings. Correctness uses the normal agent profile.

## Measurements

Five paired Bowser preparation runs, locked CPU 14, millions of instructions:

| Source | Merged control -> final | Supplied main -> final |
| --- | ---: | ---: |
| base.js | 897.355 -> 896.663 (-0.077%) | 895.725 -> 896.628 (+0.101%) |
| TypeScript | 1,369.425 -> 1,369.148 (-0.020%) | 1,351.716 -> 1,369.233 (+1.296%) |

Preparation is effectively flat. The remaining TypeScript difference versus
older main is present in the merged control and is not recovered by this change.
No claim that all preparation regressions have been eliminated.

Actual `Body` layout: 520 -> 496 bytes. At base's diagnostic checkpoint, 1,873
full bodies retain 973,960 -> 929,008 bytes of headers (-44,952 bytes). Compact `PreparedBody` and `Leaf` records are both 16 bytes in the layout
check; their capacity is not charged as full bodies. Guest code/data, allocator slack, compiler scratch and
shared runtimes remain additional costs.

Matched ELF `.text*` (`size -A`): probe 36,393,264 -> 36,388,464 bytes (-4,800);
CLI 46,802,672 -> 46,794,816 bytes (-7,856). Boa remains linked.

Seven interleaved RSS pairs, KiB / median minor faults:

| Source | Control | Final |
| --- | ---: | ---: |
| base.js | 59,964 / 10,240 | 59,672 / 10,245 |
| TypeScript | 83,420 / 18,109 | 83,044 / 18,120 |

RSS differences are well below the host's 3 MiB noise threshold. No process RSS
or fault improvement is claimed. Sources and runtime caches use absolute paths.

Seven interleaved eval pairs cover small regexp/template factories, dense
invoked/unused factories, and the class fallback. Instruction changes range
from -0.039% to +0.017%: effectively flat. The prior unused-dense fault increase
remains: matched control 5,590 -> final 5,606 faults, without a meaningful RSS
change. The cause still needs profiling before broader eval admission.

Seven-run `vs-quickjs.py`, locked CPU 14: Bowser print(0) **32.5 MiB / 1,716
minor faults**, versus QuickJS 3.5 MiB / 260. Final page wall median 0.158 s
versus QuickJS 0.165 s; these absolute results include merged trunk changes.
Receipts: `prep-control/`, `prep-paired/`, `prep-final/`, `rss.json`, `vsq/`,
`eval-metrics/`, `layout-{control,final}.log`, `size-*.txt`, `summary.txt`.

## Correctness and handoff

- Normal agent-profile `--lib`: 454 passed, 22 ignored, zero failures.
- Encode-checked linked corpus, threshold 2: 18 cases (both optimizer settings),
  321 interpreter entries, 141 promotions, zero failures.
- Independent corpus, infinity: 18 cases, zero regressions; no unexpected
  below-threshold native bodies or first-use contexts.
- Focused layout/leaf-sharing unit check passes.
- Test262, threshold 2: 834/834 variants pass at **each** optimizer setting.
  Optimized run recorded with `scripts/test262-progress.py record`.
- Protected-path and whitespace checks pass.

Separate seven-run main-binary scoreboard block: main/final Bowser print(0)
32.6/32.5 MiB and 1,692/1,716 faults; page 0.163/0.158 s, 64.0/65.3 MiB and
11,708/11,595 faults. Blocks are sequential and include all intervening trunk
changes, so these are context, not an attributed lane win. `vsq-main/` has the
main receipt. The fixed-runtime floor remains.

No checkpoint gate or full corpus run. No protected file edits.

Corpus filter:
`tier0-pattern-bindings,tier0-spread-patterns,tier0-function-constructors,tier0-catch-direct-eval-declarations,oxc-tiered-eval-literals,oxc-tiered-eval-factories,tier0-eval-contexts,tier0-class-body-context,tier0-class-field-captures`.
Lane-check Test262: `language/expressions/assignment/dstr`,
`language/statements/variable/dstr`.

Next: move contextual class helper outlining to the checked Oxc owner and remove
the remaining tiered direct/indirect-eval shell and Boa scope adapter. Module
loading, deferred native bodies and the shared interner already use Oxc/engine
owners. Shared JAWSM AST types still depend on Boa; vendor/Cargo deletion remains
outstanding. Separate evals of identical source still share template identity
incorrectly, and derived-callers' pre-super this-reading eval arrows retain the
previous limitation. This cleanup does not address those existing issues.
