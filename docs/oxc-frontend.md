# Oxc native frontend on direct preparation

Branch: `agent/oxc-frontend`. Session base: `7cfe6b2d`; merged main `d87b2531`.

## Integration

- Retained main's oxc-only direct preparation and lazy bytecode emission.
  `src/tier0/direct.rs` is unchanged from main. Initial/page units and later
  independent scripts enter the direct path before legacy selection/lowering.
- Oxc native body lowering runs only from `compile_lazy_unit`, on promotion or
  first use of native-only bodies. Legacy island lowering remains on the old
  preparation/native fallback path; direct preparation never enters it.
- Resolved resource-owner eligibility using main's `Using | AwaitUsing` guard,
  including for-head declarations. Native fallback scope materialization uses
  the translator's interner.
- Combined lazy cache identity:
  `tier0-direct-lazy-emission-resource-owner-oxc-lowering-v67`.

## Repairs exposed by the merged corpus

- `large-local-slots.js` exhausted the 8 GiB test scope in both linked and
  independent execution. Oxc native call lowering snapshots every argument in
  a local, then reloads them all into `array.new_fixed`; the fixture has about
  14,000 arguments. Its native eligibility now caps calls/constructors at 64
  arguments and uses the existing streaming general fallback above that cap.
  The focused regression passes in both optimization modes. This is a bounded
  guard, not a claim that oxc wide-call lowering itself has been optimized.
- Main excludes `static` and its trivia from catalog method source ranges.
  Class lowering previously looked up raw AST starts and panicked when the
  containing factory promoted. Static methods now locate the canonical start
  in the existing sorted plan vector, without source rescanning or another
  index. Ordinary method lookup is unchanged.
- Added `tests/js/oxc-native-static-method-spans.js`: promoted factories with
  block/line comments, getters, async/generator methods, lone-surrogate names,
  and source reflection. The focused linked class selection passes 10 cases /
  110 native compilations; ordinary modules pass both compiler variants.

## Validation

Final-source results (`target/direct-merge/`):

- Encode-checked linked corpus: 828 cases each at inf and 2, zero failures.
- Encode-checked independent corpus: 828 cases each at inf and 2, zero
  regressions or inherited failures. Inf checks no promotion of bytecode-backed
  functions; main permits native-only bodies and borrowed native helpers.
- Full `scripts/agent-cargo.sh test --lib`: 350 passed, 20 ignored, zero failures.
- New static-method regression: ordinary modules pass both compiler variants.
- `FERROSCRIPT_OXC_NATIVE_STATS=1`, full tests/js linked corpus at threshold 2:
  4,030 native body compilation requests; 3,618 oxc and 412 Boa fallback.
  Separately: 91 islands, all oxc; two eager-child Boa fallbacks. These counters
  do not imply that every native body or all preparation paths avoid Boa.
- Final-source release probes built with `scripts/agent-cargo.sh rustc --release`
  (the agent wrapper fixes the profile for `build`, so `build --release` is
  rejected). Measurements ran after our builds/tests, CPU 10, one compiler
  thread, median of three instruction samples; wall times are not used.
- Zoo (`bench/tier0/steady.py`, selected raytrace/richards/deltablue, three
  warmups, setup subtracted, linked threshold 2 versus linked eager):
  raytrace **-1.565%**, richards **-0.061%**, deltablue **+0.308%**. All pass +5%.
- Preparation (`bench/tier0/prepare-measure.py --phases=total --details=none`):

| Source | CLI instructions | Bowser instructions | Supplied main baseline | Bowser delta |
| --- | ---: | ---: | ---: | ---: |
| base.js | 1.136428G | 1.136411G | 1.135G | +0.124% |
| typescript.js | 1.809792G | 1.809862G | 1.808G | +0.103% |

Both configurations pass the 2% budget. Both reference/candidate arguments used
our final release probe; the comparison above uses the supplied main baselines,
not a newly built main probe. Independent fresh processes/caches were sampled.
Raw receipts: `target/direct-merge/zoo.json`, `target/direct-merge/prep/results.json`.
The old 6.77G base.js preparation path has not returned.

`git diff --check` and `scripts/agents.py check --path .` pass. Test262 was not
rerun in this session; the integrator should run the directories below in both
requested tiering modes and with its optimized rerun.

## Cost and remaining work

No extra owner parsing, Boa compatibility trees, persistent cache, retained AST
or new runtime allocation was added to direct preparation. Native plan lookup
uses logarithmic search and no new allocation. The wide-call guard preserves
main's general fallback behavior rather than retaining a huge live argument
set in the new lowerer. Resident memory and generated code size were not
measured; the observed failure was the 8 GiB scope kill, not a sampled peak.

The existing oxc body/class lowering still has conservative fallbacks for
unsupported private/class shapes, destructuring catches and other native
syntax. Legacy island parsing is intentionally retained without expanding its
reach. Next: stream wide oxc calls into JSArgs, including constructor and
suspension semantics, before removing the guard; continue native body migration
without changing direct preparation.

Integrator Test262 directories: `language/expressions/class`,
`language/statements/class`, `language/expressions/call`,
`language/expressions/new`, `language/statements/try`,
`language/expressions/super`, `language/expressions/arrow-function`,
`language/expressions/new.target`.
