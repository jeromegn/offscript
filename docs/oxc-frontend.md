# Oxc native loop-exit performance repair

Branch `agent/oxc-frontend`; session base `928463b7` (session 16).
This session fixes the session 15 Zoo failure and rechecks session 16.
No Boa fallback, runtime helper, unit format or cache identity changed.

## Cause and fix

The newly accepted `break` statements let oxc lower SplayTree's hot `splay_`
function. `oxc_scope_target` saved/restored `$scope` for every escaping branch,
even when the body could not change it. Its nullable snapshot and restoring
cast made binding analysis opaque. The entire function lost local/scalar
binding optimization: 68 name-keyed operations remained, including 41 reads,
and a function Scope allocation. Boa's equivalent body had zero reads and zero
Scope allocations.

The oxc lowering now checks scope mutations in the emitted body before creating
a snapshot. Scope-preserving exits keep ordinary binding optimization, and
iterations still emit their continue target. Bodies that may change scope,
including raw instructions, retain the general restoration/cleanup path.
Nested instructions are borrowed during this compiler-only scan; no payloads,
containers or ASTs are copied. The scan runs only for escaping branches and
stops at the first possible mutation.

Fixed oxc `splay_` has zero name-keyed reads, zero Scope allocations and no loop
snapshot, matching Boa's fast path. The actual printed function bodies occupy
18,972 bytes before and 15,363 after (Boa: 16,237); these are **WAT text** sizes,
not binary Wasm or Cranelift code sizes. No aggregate RSS claim is made.
The removed Scope/entry storage and snapshot root reduce live runtime state;
scoped loops retain their previous costs. No new cache, queue, host crossing
or persistent representation was introduced.

## Measurements

`bench/tier0/steady.py`, restricted to the four requested Zoo workloads by a
scratch import wrapper; shipping release probe, CPU 10, three repetitions,
three warmups, one compiler/Rayon thread. Compilation and tier-up occur outside
the counted window; every sample checks zero steady-window compilations.
All percentages below compare linked threshold 2 against linked eager execution.
Two warmups give a different splay result; these runs match the integrator's
three-warmup setting.

| Workload | Session 15 before | Session 15 fixed | Session 16 before | Session 16 fixed |
| --- | ---: | ---: | ---: | ---: |
| splay | +50.803% | +1.206% | +50.801% | +1.205% |
| raytrace | -1.565% | -1.565% | -1.565% | -1.565% |
| richards | -0.064% | -0.064% | -0.064% | -0.064% |
| deltablue | +0.309% | +0.309% | +0.309% | +0.309% |

Session 16 splay falls from 2,582,612,326 to 1,733,239,826 counted instructions
(32.89% fewer). Its eager reference is 1,712,598,617 instructions.

Session 15's reference probe was copied from the read-only check worktree at
`2f398840`. Its fixed probe was rebuilt from that revision's three changed
compiler files plus this fix, with session 16 sources restored afterwards.
Session 16 was measured before and after the fix at `928463b7`.
Receipts, matched binaries and generated WAT: `target/splay-fix/`;
JSON files: `session15-before.json`, `session15-final.json`,
`session16-before-warm3.json`, `session16-final.json`.

## Correctness and handoff

- Expanded `oxc-native-loop-control.js` with scope-preserving continue, nested
  break, labelled break and parameter/var checks; ordinary whole-module
  execution passes default and unoptimized configurations (2/2).
- Encode-checked linked and independent threshold-2 selections each pass 10/10
  variants, both compiler configurations: loop control, scope restoration,
  switch, script ABI and class binding cases.
- Test262 `language/statements/while` and `language/statements/break`:
  112/112 at threshold 2, repeated with `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`:
  112/112. The CLI was rebuilt before both runs.
- An initial test-wrapper invocation misplaced its filter before `--`, launching
  unrelated ignored diagnostics. It was stopped and excluded; the reported
  clean runs each executed exactly the requested corpus test.

Diff checks and `scripts/agents.py check --path .` pass.

Integrator Test262 directories: `language/statements/while`,
`language/statements/break`, `language/statements/continue`. Run the standard
lane check after this commit.

Remaining risk: bodies that actually change scope still use conservative
snapshots and may retain name-keyed bindings. This repair deliberately leaves
that general path intact. Broader Scope snapshot analysis is a separate change.
Fields and instance private branding remain the next frontend work; they were
not started in this regression-repair session.
