# Oxc frontend lane

Branch: `agent/oxc-frontend`. Session baseline `2c6f6587`, after the required
merge of `test262/trunk` (`3b1c4b94`).

## Deliverable

Remove the module compatibility frontend. Ordinary/backend scripts were migrated
in the preceding session; contextual eval and deferred bodies remain separate
follow-up work. No unit format, runtime ABI or cache identity changed.

- Dynamic module units and whole-module bundles use checked oxc syntax directly.
  Remove the retry through Boa parsing, scope adaptation and module-to-script AST
  construction, and delete `src/module_units.rs`.
- Make the oxc module API return a result directly. Unsupported import phases,
  unpaired-surrogate specifiers and unsupported lowering return explicit errors
  before translator mutation. Parser/semantic failures retain `Syntax` categorization.
- Remove the Boa module variant from dynamic units and the unused module syntax
  support entry point. Engine source no longer consumes `boa_ast::Module` or
  invokes the Boa module parser.
- Move the two existing runtime module regressions to `src/oxc_module.rs`. They
  cover live imports, cycles, namespaces, default function names, top-level await,
  import attributes, dynamic import jobs and failures. Remove the obsolete Boa
  AST-equality test.
- Runtime module requests remain eager: the loader only supplies tier thresholds
  for eval and dynamic function constructors, not module requests.

## Checks

- Test262 merge-queue directories: `language/module-code` and
  `language/expressions/dynamic-import`.
- Baseline and candidate each pass all 1,762 selected variants at both JavaScript
  optimization settings; zero passing-variant regressions.
- Library: 402 passed, 18 ignored; includes the relocated runtime regressions.
- Filtered tier-0 corpus, threshold 2 with a fresh local cache: 10 cases,
  124 interpreter entries, 76 native compilations, zero failures; both optimization
  settings. Independently linked corpus at infinity: 10 cases, zero regressions;
  it retains the assertion of no native compilation below the threshold.
- Corpus filter: `oxc-module-graph-features,oxc-native-script-abi,oxc-native-patterns,oxc-runtime-preludes,oxc-strict-script`.
- `scripts/agents.py check --path .` and `git diff --check` pass.

## Cost model and measurements

Accepted modules already used oxc. The deletion removes a second parser, AST,
module-wrapper builder and scope/lowering pipeline from the executable; ordinary
script preparation should do effectively the same work. No new cache, runtime
root, allocation, copy or retained capacity was introduced. Syntax arenas and
catalogs remain compile-local. The surviving module linker still materializes
request maps, import/export metadata and its registration JSON once per module.

Matched before/after `.text` bytes (`size -A`, default wrapper host profile):

| Binary | Before | After | Reduction |
| --- | ---: | ---: | ---: |
| CLI | 58,254,336 | 58,090,160 | 164,176 (0.28%) |
| Preparation probe | 47,548,752 | 47,385,216 | 163,536 (0.34%) |

These are the `test262` Rust profile, not release. Matched Bowser preparation
instructions (three repetitions, CPU 18 under the shared measurement lock):
base.js 1,421,618,362 / 1,421,944,586; TypeScript
2,241,908,380 / 2,241,786,685. Changes (+0.023% / -0.005%) establish no meaningful
change in preparation work. The wrapper profile has extra host overhead and
must not be compared with release main for performance conclusions.

Final release `.text`: CLI 44,414,944 bytes; preparation probe 37,055,856 bytes.
Release comparisons below include merged trunk work and must not be attributed
to this deletion. CPU 18, shared measurement lock; seven RSS/head-to-head runs
and three instruction-counter runs.

Interleaved `rss-measure.py`, supplied main / candidate:

| Preparation | Peak KiB | Minor faults |
| --- | ---: | ---: |
| print(0) | 35,696 / 34,592 | 2,100 / 2,122 |
| base.js | 77,628 / 76,568 | 19,063 / 19,081 |
| TypeScript | 102,812 / 101,772 | 26,339 / 26,218 |

The roughly 1-MiB peak differences are below the host's noise floor. Release
Bowser total instructions, main / candidate: base.js 853,203,013 / 840,313,862;
TypeScript 1,297,232,069 / 1,283,708,244. The matched-profile experiment above
shows this module deletion does not explain those preparation differences.

Final `vs-quickjs.py`, Ferroscript / QuickJS-NG:

| Workload | Wall s | Peak MiB | Minor faults |
| --- | ---: | ---: | ---: |
| print(0) preparation | .010 / .001 | 33.9 / 15.1 | 2,125 / 234 |
| base.js preparation | .148 / .162 | 74.7 / 35.0 | 19,082 / 8,604 |
| TypeScript preparation | .246 / .231 | 99.3 / 66.2 | 26,227 / 16,638 |
| Page | .206 / .173 | 64.6 / 35.1 | 17,085 / 8,651 |

Wall/CPU times varied substantially on the busy host; no speed improvement is
claimed for this step. QuickJS memory and fault gaps remain.

Exact binaries, full `size -A` output, logs and JSON remain under
`target/oxc-session34/`. Scratch and temporary files remain inside the worktree.
Release builds use `agent-cargo.sh rustc --release` through its passthrough, under
one of the same host-wide `build.N` locks, CPU mask and 4-GiB build scope; the
normal wrapper's build command fixes its profile to `test262`.

## Remaining work and risks

Unsupported module lowering now reports directly instead of trying Boa. The
selected module/import syntax has no regressions; broader gates belong to the
integrator. This session does not establish a resident-memory improvement.

Next remove contextual eval and deferred-body compatibility consumers in
`src/units.rs`, `src/lazy.rs` and `src/script_frontend.rs`. Preserve private-name,
super, new-target, lazy-selection and unsupported-context behavior. Then retire
the engine's Boa scope adapter, migrate shared JAWSM AST/interner types, and only
after the consumer inventory is empty remove Cargo entries and `vendor/boa-*`.
