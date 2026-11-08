# Oxc frontend lane

Branch `agent/oxc-frontend`, merged `test262/trunk` `e8e8765e`; nothing pushed.

## Deliverable

Recover preparation work before further Boa deletion. The contextual-fallback
check now uses the existing source-ordered summary spans to skip statement and
expression subtrees that cannot contain a summarized creation site. Previously,
any summarized function caused a walk of every expression in its fragment.
A positive contextual result stops the scan.

Empty-body function declarations scan their parameters directly. Their bodies
cannot contain contextual creation keys; parameter initializers still can.
The general visitor retains computed method/object-property and `with` checks.
The regression covers nested arrays/objects, keys using `new.target`, `super`
and `yield`, parameter-initializer methods on an empty-body function, and a cold
closure created inside `with`.

The two recursive visitor entry points deliberately stay out of line. Inlining
the new guards into generic walkers grew the visitor and executable-backed RSS.
Visitor-labelled symbol bytes are 18,839 in the control and 13,438 in the final
build. No map, source copy, decoded name, arena allocation, cache or retained
root is added. The extra range searches are bounded by this parse session.
AST containment and sorted summary starts are existing fallback invariants.

No unit format or cache identity changes. Boa remains linked. Module loading
and deferred native bodies already use Oxc; the interner is engine-owned.
Contextual eval outliners and shared JAWSM AST types still need migration before
removing the Boa crates and Cargo entries.

## Measurements

Final frozen binaries, hashes, commands and raw benchmark logs:
`target/oxc-session46/compact/`. Earlier range-only/inlined-guard experiments are
outside that directory; do not confuse them with the final implementation.
Control: worktree `e8e8765e`. Supplied main: frozen `92eb6800`, checked against
its revision-named probe/CLI hashes.

Control/candidate use the agent wrapper with release settings: opt-level 3 for
root/dependencies, thin LTO, sixteen codegen units, incremental/debug assertions/
overflow checks disabled. CPU 14 holds its shared measurement lock; compiler and
Rayon threads are one. Runtime caches are seeded before sampling. RSS work paths
are absolute. Builds and tests exclude measurement CPUs 14/15.

`prepare-measure.py`, five-sample repeat, median millions of user instructions:

| Source/configuration | Control -> candidate | Change |
| --- | ---: | ---: |
| base / Bowser | 924.636 -> 918.513 | -0.66% |
| TypeScript / Bowser | 1,387.123 -> 1,377.585 | -0.69% |
| base / CLI | 924.706 -> 918.490 | -0.67% |
| TypeScript / CLI | 1,387.193 -> 1,377.587 | -0.69% |

Independent three-sample runs agree: Bowser base -0.68%, TypeScript -0.70%.
Most of the reduction is in `stream executable pass`. Dense 4,096-function
sources improve 2.1%; the 24-function source is effectively unchanged. Unit Wasm
sizes match the control for all measured sources/configurations.

Separate supplied-main comparison: Bowser base 919.420M -> 918.366M (-0.11%);
TypeScript 1,386.289M -> 1,377.399M (-0.64%). This removes the current measured
supplied-main instruction gap. It does not causally isolate the historical
2.6% d2ea9b4b report: other streaming preparation changes have since landed.

CLI ELF `.text*`: 46,216,672 -> 46,210,160 bytes (-6,512).
ELF file: 86,273,528 -> 86,269,592 bytes (-3,936). This is not a Boa deletion.

`rss-measure.py`, seven interleaved samples with both ELF files pre-read before
each child; least peak KiB / median minor faults:

| Source | Control -> candidate |
| --- | ---: |
| print(0) | 34,144 / 2,183 -> 33,388 / 2,202 |
| base | 64,040 / 10,694 -> 63,188 / 10,737 |
| TypeScript | 88,188 / 18,888 -> 87,140 / 18,902 |

RSS differences are below the host's 2–3 MiB noise floor: no resident-memory
win is established. Faults increase slightly; the unprimed run showed +218 on
base, versus +43 in the primed repeat. No fault win is claimed. CPU samples are
noisy, so the demonstrated preparation benefit is fewer user instructions.

The discarded inlined layout showed +3–5 MiB RSS. An exit-time `/proc` snapshot
attributed approximately 4.9 MiB of its 5.0 MiB difference to executable-backed
pages; it was not a peak-heap profile. The final out-of-line layout removes that
observed RSS increase and shrinks linked code. No heap-allocation change is
expected from this allocation-free visitor change.

Seven-run `vs-quickjs.py`: final Bowser print(0) is **32.5 MiB / 2,157 faults**;
QuickJS is 3.4 MiB / 260. Candidate base: 61.9 MiB / 10,709; TypeScript:
85.3 MiB / 18,853. Page: 0.235 s / 64.5 MiB / 11,745 versus QuickJS
0.284 s / 35.1 MiB / 8,680. Wall/CPU times shifted across measurement blocks;
no causal page speedup is established. The QuickJS memory/fault gap remains.

## Correctness and next step

- Root `--lib`: 443 passed, 21 ignored, zero failures.
- New ordinary whole-module regression: default and unoptimized both pass.
- Test262: 2,434/2,434 variants pass at each optimizer setting, threshold 2.
- Protected-path and diff checks pass.

The post-compaction encode-checked linked selection passes eight variants:
142 interpreter entries, 24 native compilations, zero failures. Independent
infinity passes eight cases with zero native compilations or regressions.
Corpus filter:
`tier0-preparse-contextual-ranges,tier0-preparse-methods,tier0-preparse-eager-fallback,with-statement-scopes`.

Lane-check Test262 directories: `language/expressions/object`,
`language/statements/with`, threshold 2 at both optimizer settings.
No checkpoint gate or full corpus was run.

Continue callable eval creation/island outlining with checked Oxc syntax,
including factories and contextual classes, preserving interpreter-only
execution at infinity. Then migrate shared JAWSM AST types and delete
`vendor/boa-ast`, `vendor/boa-parser` and their Cargo entries. Oxc parsing,
semantic/catalog work, body emission, placement and the large fixed executable
mapping remain; this scan change does not remove those costs.
